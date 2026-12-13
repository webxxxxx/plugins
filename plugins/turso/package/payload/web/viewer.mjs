// Turso 的网页查看器：选库、表/视图列表、分页表格（可改/增/删行）、
// SQL 控制台（SELECT 结果直接进表格）。
//
// 页面只做展示和编辑：数据由插件的 rows / query 能力在宿主侧取好，
// SQLite 用 json_group_array 把行序列化成 JSON（BLOB 显示成
// [blob N bytes]），写操作交给 update_row / insert_row / delete_row，
// 由插件把值转成 SQL 字面量。所以这里既不解析 CLI 的 `a|b` 文本，
// 也不会把用户输入拼进 SQL。
import { pluginUI } from './plugin-ui.mjs';

const ui = pluginUI();
const $ = (id) => document.getElementById(id);

const CUSTOM = '__custom__';
const STORE_DB = 'turso.viewer.db';
const STORE_TABLE = 'turso.viewer.table';
const SELECT_RE = /^\s*(select|with|values)\b/i;
const WRITE_RE = /^\s*(create|drop|alter|insert|update|delete|replace|vacuum|attach|detach)\b/i;

const state = {
  databases: [],
  defaultDatabase: '',
  database: '',
  tables: [],
  filter: '',
  table: null,
  view: 'table', // table | query
  // 编辑目标：表视图就是 state.table；查询结果是那条 SELECT 的基表（来自
  // query 返回的 table），拼不出来时为 null，整个表格只读。
  keyTable: null,
  querySql: '',
  columns: [],
  types: {},
  rows: [],
  rowids: [],
  editable: false,
  total: null,
  limit: 100,
  offset: 0,
  loading: false
};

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

function remember(key, value) {
  try {
    window.localStorage.setItem(key, value);
  } catch (_) {
    // 隐私模式下 localStorage 不可写，记住选择只是 convenience。
  }
}

function remembered(key) {
  try {
    return window.localStorage.getItem(key);
  } catch (_) {
    return null;
  }
}

/** 给每次能力调用带上当前选中的库；空串表示用配置里的 db。 */
function call(name, args = {}, options) {
  const payload = Object.assign({}, args);
  if (state.database) payload.database = state.database;
  return ui.invoke(name, payload, options);
}

/* ---- 顶部：库信息 --------------------------------------------------- */

async function loadInfo() {
  try {
    const text = await call('info');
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

/* ---- 顶部：选数据库 -------------------------------------------------- */

async function loadDatabases() {
  try {
    const payload = JSON.parse(await ui.invoke('databases'));
    state.databases = Array.isArray(payload.databases) ? payload.databases : [];
    state.defaultDatabase = payload.default || '';
    renderDatabaseSelect();
  } catch (error) {
    setNotice('列不出数据库：' + errorText(error));
  }
}

function renderDatabaseSelect() {
  const select = $('database');
  select.innerHTML = '';
  const seen = new Set();
  for (const entry of state.databases) {
    const option = document.createElement('option');
    option.value = entry.file;
    option.textContent = entry.size
      ? entry.file + ' · ' + formatBytes(entry.size)
      : entry.file;
    select.append(option);
    seen.add(entry.file);
  }
  const custom = document.createElement('option');
  custom.value = CUSTOM;
  custom.textContent = '自定义路径…';
  select.append(custom);

  // 配置里的库可能在 data 目录外面，databases 也给了它；万一没有，
  // 仍然让当前选择出现在下拉里，否则界面会显示成第一个库。
  const current = state.database || state.defaultDatabase;
  if (current && !seen.has(current)) {
    const option = document.createElement('option');
    option.value = current;
    option.textContent = current;
    select.append(option);
  }
  if (current) select.value = current;
}

async function switchDatabase(file) {
  state.database = file;
  state.table = null;
  state.view = 'table';
  state.offset = 0;
  state.rows = [];
  state.rowids = [];
  state.columns = [];
  state.total = null;
  remember(STORE_DB, file);
  setNotice('');
  await Promise.all([loadInfo(), loadTables()]);
  const next = state.tables[0] || null;
  if (next) {
    await selectTable(next);
  } else {
    renderGrid();
  }
}

/* ---- 左侧：表和视图 -------------------------------------------------- */

async function loadTables() {
  try {
    const text = await call('tables');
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
    button.setAttribute('aria-selected', name === state.table && state.view === 'table' ? 'true' : 'false');
    button.addEventListener('click', () => selectTable(name));
    item.append(button);
    list.append(item);
  }
  $('tables-empty').hidden = shown.length > 0;
  $('tables-empty').textContent = state.tables.length
    ? '没有匹配的表名。'
    : '这个库还没有表。下面执行 CREATE TABLE 试试。';
}

/* ---- 右侧：一页行 / 查询结果 ----------------------------------------- */

async function selectTable(name) {
  state.table = name;
  state.view = 'table';
  state.querySql = '';
  state.offset = 0;
  renderTables();
  remember(STORE_TABLE, name);
  await Promise.all([loadRows(), loadStructure()]);
}

async function loadRows() {
  const name = state.table;
  if (!name) return;
  state.loading = true;
  // 标题跟着 renderGrid 走，不在这里提前改：先改标题再换表格的话，
  // 旧库的行会顶着新表名留几十毫秒，双击就打到已经作废的那批单元格上。
  $('table-meta').textContent = '读取中…';
  try {
    const text = await call('rows', { table: name, limit: state.limit, offset: state.offset });
    if (state.table !== name || state.view !== 'table') return; // 用户已经切走
    const payload = JSON.parse(text);
    applyPayload(payload);
    setNotice('');
    renderGrid();
  } catch (error) {
    if (state.table !== name) return;
    state.rows = [];
    state.rowids = [];
    state.columns = [];
    state.total = null;
    state.editable = false;
    renderGrid();
    $('table-meta').textContent = '读取失败';
    setNotice('读不到 ' + name + '：' + errorText(error));
  } finally {
    state.loading = false;
  }
}

function applyPayload(payload) {
  state.keyTable = typeof payload.table === 'string' && payload.table ? payload.table : null;
  state.columns = Array.isArray(payload.columns) ? payload.columns : [];
  state.rows = Array.isArray(payload.rows) ? payload.rows : [];
  state.rowids = Array.isArray(payload.rowids) ? payload.rowids : [];
  state.editable = Boolean(payload.editable);
  state.total = Number.isFinite(payload.total) ? payload.total : null;
}

/** 列类型只是表头的提示；读不到就不显示，不影响表格。 */
async function loadStructure() {
  const name = state.table;
  if (!name) return;
  try {
    const text = await call('describe', { table: name });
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
  const isQuery = state.view === 'query';
  head.innerHTML = '';
  body.innerHTML = '';

  if (!state.table && !isQuery) {
    empty.hidden = false;
    empty.textContent = '左侧选一个表，这里显示它的行。';
    wrap.scrollTop = 0;
    updateToolbar();
    return;
  }

  if (!state.columns.length) {
    empty.hidden = false;
    empty.textContent = isQuery ? '查询没有返回行（列名也取不到）。' : '这张表没有列。';
    updateToolbar();
    return;
  }

  const editableHere = state.editable && Boolean(state.keyTable);
  const showActions = editableHere;
  const renderedTable = state.keyTable;
  const headerRow = document.createElement('tr');
  const rowno = document.createElement('th');
  rowno.className = 'rowno';
  rowno.textContent = '#';
  headerRow.append(rowno);
  for (const column of state.columns) {
    const cell = document.createElement('th');
    cell.append(column);
    const type = state.types[column];
    if (type && !isQuery) {
      const hint = document.createElement('span');
      hint.className = 'type';
      hint.textContent = type;
      cell.append(hint);
    }
    headerRow.append(cell);
  }
  if (showActions) {
    const cell = document.createElement('th');
    cell.className = 'actions';
    cell.textContent = '操作';
    headerRow.append(cell);
  }
  head.append(headerRow);

  state.rows.forEach((row, index) => {
    const line = document.createElement('tr');
    const number = document.createElement('td');
    number.className = 'rowno';
    number.textContent = String((isQuery ? 0 : state.offset) + index + 1);
    line.append(number);
    for (let column = 0; column < state.columns.length; column += 1) {
      line.append(cellFor(row ? row[column] : undefined, index, column, editableHere, renderedTable));
    }
    if (showActions) {
      const actions = document.createElement('td');
      actions.className = 'actions';
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'row-del';
      remove.textContent = '删除';
      remove.title = '删除这一行';
      remove.addEventListener('click', () => deleteRow(index, renderedTable, state.rowids[index]));
      actions.append(remove);
      line.append(actions);
    }
    body.append(line);
  });

  empty.hidden = state.rows.length > 0;
  empty.textContent = state.rows.length ? '' : '这一页没有行。';
  wrap.scrollTop = 0;
  updateToolbar();
}

function cellFor(value, rowIndex, columnIndex, editableView, table) {
  const cell = document.createElement('td');
  if (value === null || value === undefined) {
    cell.className = 'null';
    cell.textContent = 'NULL';
  } else if (typeof value === 'number') {
    cell.className = 'num';
    cell.textContent = String(value);
  } else if (typeof value === 'string') {
    if (/^\[blob \d+ bytes\]$/.test(value)) {
      cell.className = 'blob';
    }
    cell.textContent = value;
    cell.title = value;
  } else {
    cell.textContent = JSON.stringify(value);
    cell.title = cell.textContent;
  }

  // 只有拿得到 rowid 的行才能就地改；BLOB 占位文本不是原值，改它等于
  // 把二进制换成一串字面量，所以直接不给编辑。
  const blob = cell.classList.contains('blob');
  const rowid = state.rowids[rowIndex];
  if (editableView && state.editable && !blob && rowid !== null && rowid !== undefined) {
    cell.classList.add('editable');
    cell.title = (cell.title ? cell.title + '\n' : '') + '双击修改';
    cell.addEventListener('dblclick', () => beginEdit(rowIndex, columnIndex, cell, table, rowid));
  }
  return cell;
}

/* ---- 就地改单元格 --------------------------------------------------- */

function cellInputValue(value) {
  if (value === null || value === undefined) return 'NULL';
  if (typeof value === 'string') return value;
  return String(value);
}

/** 输入框文本 → 要写进库的 JSON 值。类型跟着原值走，避免把数字存成文本。 */
function parseCellValue(text, original) {
  const trimmed = text.trim();
  if (/^null$/i.test(trimmed)) return null;
  if (typeof original === 'number' && /^-?\d+(\.\d+)?([eE][-+]?\d+)?$/.test(trimmed)) {
    return Number(trimmed);
  }
  if (typeof original === 'boolean' && /^(true|false)$/i.test(trimmed)) {
    return /^true$/i.test(trimmed);
  }
  return text;
}

function beginEdit(rowIndex, columnIndex, cell, table, rowid) {
  const column = state.columns[columnIndex];
  if (rowid === null || rowid === undefined || !column) return;
  // 单元格是上一次渲染留下的（切库/切表瞬间）：目标已经作废，别拿它写库。
  if (state.keyTable !== table) return;
  const original = state.rows[rowIndex][columnIndex];
  const input = document.createElement('input');
  input.className = 'cell-input';
  input.value = cellInputValue(original);
  input.spellcheck = false;
  cell.textContent = '';
  cell.append(input);
  input.focus();
  input.select();

  let finished = false;
  const cancel = () => {
    if (finished) return;
    finished = true;
    renderGrid();
  };
  const commit = async () => {
    if (finished) return;
    finished = true;
    const next = parseCellValue(input.value, original);
    if (Object.is(next, original) || (typeof next === 'string' && next === original)) {
      renderGrid();
      return;
    }
    // 数字列要塞字符串时先在本地拦下：交给 SQLite 会回一句
    // "datatype mismatch"，看不出是哪一列的问题。
    const type = state.types[column] || '';
    if (
      /int|real|num|dec|double|float/i.test(type) &&
      typeof next === 'string' &&
      !/^-?\d+(\.\d+)?([eE][-+]?\d+)?$/.test(next.trim())
    ) {
      renderGrid();
      setStatus(column + ' 是 ' + type + ' 列，要填数字（或 NULL）', true);
      return;
    }
    setStatus('保存 ' + column + '…');
    try {
      const reply = JSON.parse(
        await call('update_row', {
          table,
          rowid,
          changes: { [column]: next }
        })
      );
      state.rows[rowIndex][columnIndex] = next;
      setStatus(
        '已保存 ' + table + ' 第 ' + (state.offset + rowIndex + 1) + ' 行 · ' + column +
          '（影响 ' + (reply.updated ?? 0) + ' 行）'
      );
      // 查询结果会重新跑一遍 SELECT：改了 WHERE/ORDER 涉及的列，就地改
      // 内存里的值会和库里的结果对不上。
      await reloadAfterWrite();
    } catch (error) {
      renderGrid();
      setStatus('保存失败：' + errorText(error), true);
    }
  };

  input.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      commit();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      cancel();
    }
  });
  input.addEventListener('blur', cancel);
}

/* ---- 删除 / 新增行 --------------------------------------------------- */

async function deleteRow(rowIndex, table, rowid) {
  if (rowid === null || rowid === undefined || state.keyTable !== table) return;
  const where = table + ' 第 ' + (state.offset + rowIndex + 1) + ' 行';
  if (typeof window.confirm === 'function' && !window.confirm('删除 ' + where + '？')) return;
  try {
    const reply = JSON.parse(await call('delete_row', { table, rowid }));
    setStatus('已删除 ' + (reply.deleted ?? 0) + ' 行（' + where + '）');
    await reloadAfterWrite();
  } catch (error) {
    setStatus('删除失败：' + errorText(error), true);
  }
}

function openInsert() {
  if (!state.table || state.view !== 'table' || !state.editable) return;
  const fields = $('insert-fields');
  fields.innerHTML = '';
  $('insert-title').textContent = '新增行 · ' + state.table;
  for (const column of state.columns) {
    const row = document.createElement('div');
    row.className = 'field-row';
    const label = document.createElement('label');
    label.append(column);
    const type = state.types[column];
    if (type) {
      const hint = document.createElement('span');
      hint.className = 'type';
      hint.textContent = type;
      label.append(hint);
    }
    const input = document.createElement('input');
    input.dataset.column = column;
    input.dataset.type = state.types[column] || '';
    input.placeholder = '留空用默认值';
    input.spellcheck = false;
    row.append(label, input);
    fields.append(row);
  }
  $('insert-modal').hidden = false;
  const first = fields.querySelector('input');
  if (first) first.focus();
}

function closeInsert() {
  $('insert-modal').hidden = true;
}

/** 新增行时的输入框文本 → JSON 值：NULL 字面量、按列类型转数字，其余按字符串。 */
function parseInsertValue(text, type) {
  const trimmed = text.trim();
  if (/^null$/i.test(trimmed)) return null;
  const numeric = /^-?\d+(\.\d+)?([eE][-+]?\d+)?$/.test(trimmed);
  if (numeric && /int|real|num|dec|double|float|bool/i.test(type || '')) return Number(trimmed);
  return text;
}

async function submitInsert() {
  if (!state.table) return;
  const values = {};
  for (const input of $('insert-fields').querySelectorAll('input[data-column]')) {
    if (input.value === '') continue; // 留空 → 用列默认值（自增主键也就不用给）
    values[input.dataset.column] = parseInsertValue(input.value, input.dataset.type);
  }
  $('insert-ok').disabled = true;
  try {
    const reply = JSON.parse(await call('insert_row', { table: state.table, values }));
    closeInsert();
    setStatus('已插入 1 行（rowid ' + (reply.rowid ?? '?') + '）');
    // 新行通常在末尾：翻到最后一页再读，免得插完看不见。
    const total = (state.total ?? 0) + 1;
    state.offset = Math.max(0, Math.ceil(total / state.limit) - 1) * state.limit;
    await loadRows();
  } catch (error) {
    setStatus('插入失败：' + errorText(error), true);
  } finally {
    $('insert-ok').disabled = false;
  }
}

/* ---- 工具栏 --------------------------------------------------------- */

function updateToolbar() {
  const isQuery = state.view === 'query';
  const hasTable = Boolean(state.table) && !isQuery;
  $('structure').disabled = !hasTable;
  $('insert').disabled = !hasTable || !state.editable;
  $('table-title').textContent = isQuery ? '查询结果' : state.table || '选择一个表';

  const page = state.total === null ? null : Math.floor(state.offset / state.limit) + 1;
  const pages = state.total === null ? null : Math.max(1, Math.ceil(state.total / state.limit));
  $('pager').textContent = isQuery ? '— / —' : page === null ? '— / —' : page + ' / ' + pages;
  $('prev').disabled = isQuery || !hasTable || state.offset <= 0;
  $('next').disabled = isQuery || !hasTable || state.total === null || state.offset + state.limit >= state.total;

  if (hasTable) {
    const total = state.total === null ? '总数未知' : '共 ' + state.total + ' 行';
    $('table-meta').textContent = state.columns.length + ' 列 · ' + total + ' · 本页 ' + state.rows.length + ' 行';
  } else if (isQuery) {
    $('table-meta').textContent = state.columns.length + ' 列 · ' + state.rows.length + ' 行';
  } else {
    $('table-meta').textContent = '';
  }

  const hint = $('edit-hint');
  if (isQuery) {
    hint.hidden = false;
    hint.textContent = state.editable && state.keyTable
      ? '查询结果也能改：双击单元格，改完会自动重跑这条 SQL；点左侧的表切回整表视图。'
      : '这条查询只读（多表、聚合或视图取不到 rowid）；回到左侧的表可以改行。';
  } else if (!hasTable) {
    hint.hidden = true;
  } else if (state.editable) {
    hint.hidden = false;
    hint.innerHTML = '双击单元格改值：Enter 保存，Esc 取消，输入 <code>NULL</code> 置空；「＋ 新增行」和行尾的「删除」也会真的写库。';
  } else {
    hint.hidden = false;
    hint.textContent = '这个表取不到 rowid，只能查看。';
  }
}

function page(delta) {
  if (!state.table || state.view === 'query') return;
  const next = state.offset + delta * state.limit;
  if (next < 0) return;
  if (state.total !== null && next >= state.total) return;
  state.offset = next;
  loadRows();
}

/* ---- 输出面板 ------------------------------------------------------- */

function showOutput(title, text) {
  $('out-title').textContent = title;
  $('sql-out').textContent = text;
  $('out-wrap').hidden = false;
}

function hideOutput() {
  $('out-wrap').hidden = true;
  $('sql-out').textContent = '';
}

async function showStructure() {
  if (!state.table) return;
  try {
    const text = await call('describe', { table: state.table });
    showOutput('列定义 · ' + state.table, text || '(没有列)');
    setStatus(state.table + ' 的列定义：name|type|notnull|dflt_value|pk');
  } catch (error) {
    setStatus('读不到列定义：' + errorText(error), true);
  }
}

/* ---- SQL 控制台 ----------------------------------------------------- */

/** 写操作之后按当前视图刷新：查询视图重跑那条 SELECT，表视图重读这一页。 */
async function reloadAfterWrite() {
  if (state.view === 'query' && state.querySql) {
    await runQuery(state.querySql);
    return;
  }
  if (state.table) await loadRows();
}

/** 跑一条 SELECT 并把结果画进表格；失败时抛给调用方。 */
async function runQuery(sql) {
  const payload = JSON.parse(
    await call('query', { sql, limit: state.limit, offset: 0 }, { timeoutMs: 60000 })
  );
  state.view = 'query';
  state.querySql = sql;
  applyPayload(payload);
  state.offset = 0;
  renderTables();
  renderGrid();
  return payload;
}

async function runSql() {
  const sql = $('sql').value.trim();
  if (!sql) {
    setStatus('先写点 SQL。', true);
    return;
  }
  const started = performance.now();
  $('run').disabled = true;
  setStatus('执行中…');

  if (SELECT_RE.test(sql)) {
    // SELECT 的结果直接进上面的表格，不像写语句那样只有文本输出。
    try {
      const payload = await runQuery(sql);
      const elapsed = Math.round(performance.now() - started);
      setStatus(
        '查询返回 ' + state.rows.length + ' 行' +
          (payload.empty ? '（没有行）' : '') +
          (state.editable ? '，可直接改' : '') +
          '，用时 ' + elapsed + ' ms'
      );
      hideOutput();
    } catch (error) {
      setStatus(errorText(error), true);
    } finally {
      $('run').disabled = false;
    }
    return;
  }

  try {
    // pretty 排版：写语句/DDL 没有结果集，控制台的输出是给人看的。
    const text = await call('sql', { sql, format: 'pretty' }, { timeoutMs: 60000 });
    const elapsed = Math.round(performance.now() - started);
    showOutput('SQL 输出', text || '(没有输出)');
    setStatus('完成，用时 ' + elapsed + ' ms');
    // 写语句会改库：表列表、当前页的行、以及库文件大小都可能变了。
    if (WRITE_RE.test(sql)) {
      await Promise.all([loadTables(), loadDatabases()]);
      if (state.table && state.view === 'table' && state.tables.includes(state.table)) await loadRows();
    }
  } catch (error) {
    showOutput('SQL 输出', '');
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
  $('database').addEventListener('change', async (event) => {
    const value = event.target.value;
    if (value === CUSTOM) {
      $('db-custom').hidden = false;
      $('db-custom').focus();
      return;
    }
    $('db-custom').hidden = true;
    await switchDatabase(value);
  });
  $('db-custom').addEventListener('keydown', async (event) => {
    if (event.key === 'Escape') {
      $('db-custom').hidden = true;
      renderDatabaseSelect();
      return;
    }
    if (event.key !== 'Enter') return;
    event.preventDefault();
    const path = $('db-custom').value.trim();
    if (!path) return;
    $('db-custom').hidden = true;
    await switchDatabase(path);
    renderDatabaseSelect();
  });
  $('page-size').addEventListener('change', (event) => {
    state.limit = Number(event.target.value) || 100;
    state.offset = 0;
    loadRows();
  });
  $('prev').addEventListener('click', () => page(-1));
  $('next').addEventListener('click', () => page(1));
  $('structure').addEventListener('click', showStructure);
  $('insert').addEventListener('click', openInsert);
  $('insert-cancel').addEventListener('click', closeInsert);
  $('insert-close').addEventListener('click', closeInsert);
  $('insert-ok').addEventListener('click', submitInsert);
  $('insert-modal').addEventListener('click', (event) => {
    if (event.target === $('insert-modal')) closeInsert();
  });
  $('out-close').addEventListener('click', hideOutput);
  $('run').addEventListener('click', runSql);
  $('reload').addEventListener('click', async () => {
    await loadDatabases();
    await Promise.all([loadInfo(), loadTables()]);
    if (state.table && state.view === 'table' && state.tables.includes(state.table)) await loadRows();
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
  state.database = remembered(STORE_DB) || '';
  await loadDatabases();
  if (!state.database) state.database = state.defaultDatabase;
  renderDatabaseSelect();
  await Promise.all([loadInfo(), loadTables()]);
  const rememberedTable = remembered(STORE_TABLE);
  const first = state.tables.includes(rememberedTable) ? rememberedTable : state.tables[0];
  if (first) {
    await selectTable(first);
  } else {
    updateToolbar();
  }
}

boot().catch((error) => setNotice('页面初始化失败：' + errorText(error)));
