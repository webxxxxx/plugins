// Turso 的网页查看器：左侧表/视图，右侧分页表格，底部一个 SQL 控制台。
//
// 页面只做展示和翻页：每一页的行由插件的 `rows` 能力在宿主侧取好，SQLite
// 用 json_group_array 把行序列化成 JSON（BLOB 显示成 [blob N bytes]），
// 所以这里不需要解析 CLI 的 `a|b` 文本，字符串里带分隔符也不会错列。
import { pluginUI } from './plugin-ui.mjs';

const ui = pluginUI();
const $ = (id) => document.getElementById(id);

const state = {
  tables: [],
  filter: '',
  table: null,
  columns: [],
  types: {},
  rows: [],
  total: null,
  limit: 100,
  offset: 0,
  loading: false
};

const STORE_KEY = 'turso.viewer.table';

/* ---- 杂项 ---------------------------------------------------------- */

function setNotice(message) {
  const box = $('notice');
  box.textContent = message || '';
  box.hidden = !message;
}

function setStatus(message, bad) {
  const box = $('sql-status');
  box.textContent = message || '';
  box.classList.toggle('bad', Boolean(bad));
}

function errorText(error) {
  if (!error) return '未知错误';
  if (typeof error === 'string') return error;
  return error.message || String(error);
}

function formatBytes(bytes) {
  if (!Number.isFinite(bytes)) return '—';
  if (bytes < 1024) return bytes + ' B';
  const units = ['KiB', 'MiB', 'GiB'];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return value.toFixed(value >= 100 ? 0 : 1) + ' ' + units[unit];
}

/* ---- 头部：库信息 --------------------------------------------------- */

async function loadInfo() {
  try {
    const text = await ui.invoke('info');
    const fields = {};
    for (const line of text.split('\n')) {
      const at = line.indexOf(':');
      if (at > 0) fields[line.slice(0, at).trim()] = line.slice(at + 1).trim();
    }
    $('db-path').textContent = fields.database || '(未知数据库)';
    $('db-path').title = fields.database || '';
    $('engine').innerHTML = '';
    $('engine').append('引擎 ', bold(fields.engine || '未知'));
    const size = /^(\d+) bytes$/.exec(fields.size || '');
    $('size').innerHTML = '';
    $('size').append('大小 ', bold(size ? formatBytes(Number(size[1])) : fields.size || '—'));
    $('table-count').innerHTML = '';
    $('table-count').append('表 ', bold(fields.tables || '—'));
  } catch (error) {
    setNotice('读不到库信息：' + errorText(error));
  }
}

function bold(text) {
  const node = document.createElement('b');
  node.textContent = text;
  return node;
}

/* ---- 左侧：表和视图 -------------------------------------------------- */

async function loadTables() {
  try {
    const text = await ui.invoke('tables');
    const trimmed = text.trim();
    state.tables = !trimmed || trimmed === '(no tables yet)' ? [] : trimmed.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);
    setNotice('');
  } catch (error) {
    state.tables = [];
    setNotice('列不出表：' + errorText(error));
  }
  renderTables();
}

function renderTables() {
  const list = $('tables');
  const needle = state.filter.trim().toLowerCase();
  const shown = state.tables.filter((name) => !needle || name.toLowerCase().includes(needle));
  list.innerHTML = '';
  for (const name of shown) {
    const item = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = name;
    button.setAttribute('aria-selected', name === state.table ? 'true' : 'false');
    button.addEventListener('click', () => selectTable(name));
    item.append(button);
    list.append(item);
  }
  $('tables-empty').hidden = shown.length > 0;
  $('tables-empty').textContent = state.tables.length
    ? '没有匹配的表名。'
    : '还没有表。下面执行 CREATE TABLE 试试。';
}

/* ---- 右侧：一页行 --------------------------------------------------- */

async function selectTable(name) {
  state.table = name;
  state.offset = 0;
  renderTables();
  try {
    window.localStorage.setItem(STORE_KEY, name);
  } catch (_) {
    // 隐私模式下 localStorage 不可写，记住选中表只是 convenience。
  }
  await Promise.all([loadRows(), loadStructure()]);
}

async function loadRows() {
  const name = state.table;
  if (!name) return;
  state.loading = true;
  $('table-title').textContent = name;
  $('table-meta').textContent = '读取中…';
  try {
    const text = await ui.invoke('rows', {
      table: name,
      limit: state.limit,
      offset: state.offset
    });
    if (state.table !== name) return; // 用户已经切到别的表
    const payload = JSON.parse(text);
    state.columns = Array.isArray(payload.columns) ? payload.columns : [];
    state.rows = Array.isArray(payload.rows) ? payload.rows : [];
    state.total = Number.isFinite(payload.total) ? payload.total : null;
    setNotice('');
    renderGrid();
  } catch (error) {
    if (state.table !== name) return;
    state.rows = [];
    state.columns = [];
    state.total = null;
    renderGrid();
    $('table-meta').textContent = '读取失败';
    setNotice('读不到 ' + name + '：' + errorText(error));
  } finally {
    state.loading = false;
  }
}

/** 列类型只是表头的提示；读不到就不显示，不影响表格。 */
async function loadStructure() {
  const name = state.table;
  if (!name) return;
  try {
    const text = await ui.invoke('describe', { table: name });
    if (state.table !== name) return;
    const types = {};
    for (const line of text.split(/\r?\n/)) {
      const fields = line.split('|');
      if (fields.length >= 2) types[fields[0].trim()] = fields[1].trim();
    }
    state.types = types;
    renderGrid();
  } catch (_) {
    state.types = {};
  }
}

function renderGrid() {
  const head = $('grid-head');
  const body = $('grid-body');
  const wrap = $('grid-wrap');
  const empty = $('empty');
  head.innerHTML = '';
  body.innerHTML = '';

  if (!state.table) {
    empty.hidden = false;
    empty.textContent = '左侧选一个表，这里显示它的行。';
    wrap.scrollTop = 0;
    updateToolbar();
    return;
  }

  if (!state.columns.length) {
    empty.hidden = false;
    empty.textContent = '这张表没有列。';
    updateToolbar();
    return;
  }

  const headerRow = document.createElement('tr');
  const rowno = document.createElement('th');
  rowno.className = 'rowno';
  rowno.textContent = '#';
  headerRow.append(rowno);
  for (const column of state.columns) {
    const cell = document.createElement('th');
    cell.append(column);
    const type = state.types[column];
    if (type) {
      const hint = document.createElement('span');
      hint.className = 'type';
      hint.textContent = type;
      cell.append(hint);
    }
    headerRow.append(cell);
  }
  head.append(headerRow);

  state.rows.forEach((row, index) => {
    const line = document.createElement('tr');
    const number = document.createElement('td');
    number.className = 'rowno';
    number.textContent = String(state.offset + index + 1);
    line.append(number);
    for (let column = 0; column < state.columns.length; column += 1) {
      line.append(cellFor(row ? row[column] : undefined));
    }
    body.append(line);
  });

  empty.hidden = state.rows.length > 0;
  empty.textContent = state.rows.length ? '' : '这一页没有行。';
  wrap.scrollTop = 0;
  updateToolbar();
}

function cellFor(value) {
  const cell = document.createElement('td');
  if (value === null || value === undefined) {
    cell.className = 'null';
    cell.textContent = 'NULL';
    return cell;
  }
  if (typeof value === 'number') {
    cell.className = 'num';
    cell.textContent = String(value);
    return cell;
  }
  if (typeof value === 'string') {
    if (/^\[blob \d+ bytes\]$/.test(value)) {
      cell.className = 'blob';
    }
    cell.textContent = value;
    cell.title = value;
    return cell;
  }
  cell.textContent = JSON.stringify(value);
  cell.title = cell.textContent;
  return cell;
}

function updateToolbar() {
  const hasTable = Boolean(state.table);
  $('structure').disabled = !hasTable;
  $('table-title').textContent = state.table || '选择一个表';
  const page = state.total === null ? null : Math.floor(state.offset / state.limit) + 1;
  const pages = state.total === null ? null : Math.max(1, Math.ceil(state.total / state.limit));
  $('pager').textContent = page === null ? '— / —' : page + ' / ' + pages;
  $('prev').disabled = !hasTable || state.offset <= 0;
  $('next').disabled = !hasTable || state.total === null || state.offset + state.limit >= state.total;
  if (hasTable) {
    const shown = state.rows.length + ' 行';
    const total = state.total === null ? '总数未知' : '共 ' + state.total + ' 行';
    $('table-meta').textContent = state.columns.length + ' 列 · ' + total + ' · 本页 ' + shown;
  } else {
    $('table-meta').textContent = '';
  }
}

function page(delta) {
  if (!state.table) return;
  const next = state.offset + delta * state.limit;
  if (next < 0) return;
  if (state.total !== null && next >= state.total) return;
  state.offset = next;
  loadRows();
}

async function showStructure() {
  if (!state.table) return;
  try {
    const text = await ui.invoke('describe', { table: state.table });
    $('sql-out').hidden = false;
    $('sql-out').textContent = text || '(没有列)';
    setStatus(state.table + ' 的列定义：name|type|notnull|dflt_value|pk');
  } catch (error) {
    setStatus('读不到列定义：' + errorText(error), true);
  }
}

/* ---- SQL 控制台 ----------------------------------------------------- */

async function runSql() {
  const sql = $('sql').value.trim();
  if (!sql) {
    setStatus('先写点 SQL。', true);
    return;
  }
  const started = performance.now();
  $('run').disabled = true;
  setStatus('执行中…');
  $('sql-out').hidden = false;
  try {
    // pretty 排版：控制台的输出是给人看的，list 的 `a|b` 在长字段上会串列。
    const text = await ui.invoke('sql', { sql, format: 'pretty' }, { timeoutMs: 60000 });
    const elapsed = Math.round(performance.now() - started);
    $('sql-out').textContent = text || '(没有输出)';
    setStatus('完成，用时 ' + elapsed + ' ms');
    // 写语句会改库：表列表和当前表都可能变了。
    if (/^\s*(create|drop|alter|insert|update|delete|replace|vacuum|attach|detach)\b/i.test(sql)) {
      await loadTables();
      if (state.table && state.tables.includes(state.table)) await loadRows();
    }
  } catch (error) {
    $('sql-out').textContent = '';
    setStatus(errorText(error), true);
  } finally {
    $('run').disabled = false;
  }
}

/* ---- 启动 ----------------------------------------------------------- */

function bind() {
  $('filter').addEventListener('input', (event) => {
    state.filter = event.target.value;
    renderTables();
  });
  $('page-size').addEventListener('change', (event) => {
    state.limit = Number(event.target.value) || 100;
    state.offset = 0;
    loadRows();
  });
  $('prev').addEventListener('click', () => page(-1));
  $('next').addEventListener('click', () => page(1));
  $('structure').addEventListener('click', showStructure);
  $('run').addEventListener('click', runSql);
  $('reload').addEventListener('click', async () => {
    await loadInfo();
    await loadTables();
    if (state.table && state.tables.includes(state.table)) await loadRows();
  });
  $('sql').addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      runSql();
    }
  });
}

async function boot() {
  bind();
  await Promise.all([loadInfo(), loadTables()]);
  let remembered = null;
  try {
    remembered = window.localStorage.getItem(STORE_KEY);
  } catch (_) {
    remembered = null;
  }
  const first = state.tables.includes(remembered) ? remembered : state.tables[0];
  if (first) {
    await selectTable(first);
  } else {
    updateToolbar();
  }
}

boot().catch((error) => setNotice('页面初始化失败：' + errorText(error)));
