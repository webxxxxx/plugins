/**
 * WebxUI 项目工作台。
 *
 * 顶栏 + 左侧项目树 + 右侧主窗口：单栏选择、主窗口预览、双击/「编辑」进画布。
 * 所有数据都走插件能力（list_files / get_file / create_file / save_file /
 * import_file / delete_file / render），页面本身不缓存任何服务端状态的副本。
 */
import { bindDialogDismiss, closeDialog, openDialog } from "../dialogs.mjs";
import { pluginUI } from "../plugin-ui.mjs";
import { importedProjectSelection, matchWorkspaceProject } from "../workbench-model.mjs";
import { deleteProjectFlowRuns, deleteProjectWithAgentRetry } from "../workbench-run-cleanup.mjs";
import { createTreeFold } from "./tree-fold.js";
import {
  applyDevelopmentMigrations,
  callTurso,
  databaseFor,
  newId,
  saveTablePlan,
  softDeletedCounts,
} from "./table-actions.js";

bindDialogDismiss(document);

const ui = pluginUI();
const $ = (id) => document.getElementById(id);
const treeFold = createTreeFold();

const STORE_KEY = "webxui.workbench.state";
const FILE_FORMAT = "webxui-file/1";

/** @type {{files: any[], docs: Map<string, any>, selected: {kind:'project'|'page', fileId:string, page?:string}|null, expanded: Set<string>, busy: boolean}} */
let stageSeq = 0;
const state = {
  files: [],
  complexes: [],
  resources: new Map(),
  docs: new Map(),
  selected: null,
  expanded: new Set(),
  busy: false,
  /** 表设计器草稿：{ tableId, key, name, description, isNew, fields, audit, softDelete } */
  designer: null,
  /** 保存前预览：plan + 软删阻断信息 */
  pendingPlan: null,
  /** 公共表复制时临时选中的源表 */
  copyDialog: null,
};

const ICONS = {
  folder:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h3l1.4 1.6h4.6A1.5 1.5 0 0 1 14 6.1v5.4A1.5 1.5 0 0 1 12.5 13h-9A1.5 1.5 0 0 1 2 11.5z" fill="none" stroke="currentColor" stroke-width="1.4"/></svg>',
  complex:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="2" y="2.5" width="5" height="5" rx="1" fill="none" stroke="currentColor" stroke-width="1.3"/><rect x="9" y="2.5" width="5" height="5" rx="1" fill="none" stroke="currentColor" stroke-width="1.3"/><rect x="2" y="9.5" width="5" height="4" rx="1" fill="none" stroke="currentColor" stroke-width="1.3"/><rect x="9" y="9.5" width="5" height="4" rx="1" fill="none" stroke="currentColor" stroke-width="1.3"/></svg>',
  spec:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5h5.2L12 5.3v8.2A1 1 0 0 1 11 14.5H4a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1z" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M5.5 8.2h5M5.5 10.6h3.5" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>',
  backend:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="2.5" y="2.5" width="11" height="3.4" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="2.5" y="6.3" width="11" height="3.4" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="2.5" y="10.1" width="11" height="3.4" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>',
  page:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5h5.2L12 5.3v8.2A1 1 0 0 1 11 14.5H4a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1z" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M9 2.7v2.8h2.8" fill="none" stroke="currentColor" stroke-width="1.3"/></svg>',
  chevron:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6 3.5 10.5 8 6 12.5" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  pencil:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="m10.9 2.6 2.5 2.5-7.3 7.3-3.1.6.6-3.1z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/></svg>',
  trash:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 4.5h10M6.3 4.5V3h3.4v1.5M4.6 4.5l.6 8.2a1 1 0 0 0 1 .9h3.6a1 1 0 0 0 1-.9l.6-8.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  plus:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3v10M3 8h10" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/></svg>',
  external:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M9.5 2.5h4v4M13.5 2.5 7.8 8.2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M11.5 9.6v3.4a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1H7" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>',
  download:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2.5v7.5M5 7.5 8 10.5l3-3M3 13.5h10" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  publish:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 1.8 12.4 6 11 7.4 8.9 5.3v4.2H7.1V5.3L5 7.4 3.6 6z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/><path d="M3 11.5v2h10v-2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>',
  table:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="2" y="2.5" width="12" height="11" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M2.5 6h11M2.5 9.5h11M6 6v7.5" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>',
  copy:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="5" y="5" width="8" height="8" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M3 10.5V3.8A1.3 1.3 0 0 1 4.3 2.5h6.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></svg>',
  back:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M9.5 3.5 5 8l4.5 4.5" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  check:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8.3 6.4 11.6 13 4.6" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  arrowUp:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 12.5v-9M4.5 7 8 3.5 11.5 7" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  arrowDown:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3.5v9M4.5 9 8 12.5 11.5 9" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  close:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>',
};

const PUBLISH_PLATFORMS = [
  "x86_64-unknown-linux-musl",
  "aarch64-unknown-linux-musl",
  "armv7-unknown-linux-musleabihf",
  "x86_64-unknown-linux-gnu",
  "x86_64-pc-windows-msvc",
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
];

function escapeHtml(value) {
  return String(value ?? "").replace(/[&<>"']/g, (ch) =>
    ch === "&" ? "&amp;" : ch === "<" ? "&lt;" : ch === ">" ? "&gt;" : ch === '"' ? "&quot;" : "&#39;",
  );
}

function slug(title) {
  let out = "";
  let dash = false;
  for (const raw of title) {
    const ch = raw.toLowerCase();
    if ((ch >= "a" && ch <= "z") || (ch >= "0" && ch <= "9") || ch === "_") {
      if (dash && out !== "") out += "-";
      dash = false;
      out += ch;
    } else {
      dash = true;
    }
  }
  out = out.slice(0, 48).replace(/-+$/, "");
  if (out === "") return "project";
  return /^[a-z0-9]/.test(out) ? out : `file-${out}`;
}

function uniqueId(base, taken) {
  if (!taken.has(base)) return base;
  for (let index = 2; index <= 100; index += 1) {
    const candidate = `${base}-${index}`;
    if (!taken.has(candidate)) return candidate;
  }
  return `${base}-${Date.now()}`;
}

function fmtTime(seconds) {
  if (!Number.isFinite(seconds) || seconds <= 0) return "—";
  const date = new Date(seconds * 1000);
  const pad = (n) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(
    date.getHours(),
  )}:${pad(date.getMinutes())}`;
}

function toast(text, tone = "error") {
  const host = $("toasts");
  if (host === null) return;
  const node = document.createElement("p");
  node.className = tone === "success" ? "toast toast-success" : "toast";
  node.dataset.workbenchToast = "";
  node.setAttribute("role", "alert");
  node.textContent = text;
  host.append(node);
  setTimeout(() => node.remove(), 4500);
}

function setBusy(busy) {
  state.busy = busy;
  document.body.toggleAttribute("data-busy", busy);
}

function fail(error) {
  const message = error instanceof Error ? error.message : String(error);
  toast(message);
  console.error("[workbench]", error);
}

function expandOnly(id) {
  state.expanded = new Set(id ? [id] : []);
}

function remember() {
  if (state.selected === null) {
    localStorage.removeItem(STORE_KEY);
    return;
  }
  const { kind, fileId, page, tableId, tab, group, leaf } = state.selected;
  localStorage.setItem(
    STORE_KEY,
    JSON.stringify({
      kind,
      fileId,
      page: page ?? null,
      tableId: tableId ?? null,
      tab: tab ?? null,
      group: group ?? null,
      leaf: leaf ?? null,
      expanded: [...state.expanded],
    }),
  );
}

function restore() {
  try {
    const raw = localStorage.getItem(STORE_KEY);
    if (raw === null) return;
    const saved = JSON.parse(raw);
    if (typeof saved.fileId === "string") {
      const kind =
        saved.kind === "page"
          ? "page"
          : saved.kind === "table"
            ? "table"
            : saved.kind === "complex"
              ? "complex"
              : saved.kind === "simple-pages"
                ? "simple-pages"
                : saved.kind === "simple-tables"
                  ? "simple-tables"
                  : "project";
      state.selected = {
        kind,
        fileId: saved.fileId,
        ...(typeof saved.page === "string" ? { page: saved.page } : {}),
        ...(typeof saved.tableId === "string" ? { tableId: saved.tableId } : {}),
        ...(typeof saved.tab === "string" ? { tab: saved.tab } : {}),
        ...(typeof saved.group === "string" ? { group: saved.group } : {}),
        ...(typeof saved.leaf === "string" ? { leaf: saved.leaf } : {}),
      };
      // 项目树只展开最近打开的项目；兼容旧状态里保存的多个 expanded。
      expandOnly(saved.fileId);
    }
  } catch {
    // 记住上次选择是锦上添花；坏了就从头开始。
  }
}

// ---------- 能力调用 ----------

async function invoke(name, args) {
  try {
    return JSON.parse(await ui.invoke(name, args));
  } catch (error) {
    if (error?.name === "AbortError") {
      throw new Error("请求超时（30 秒）：WebXUI 插件可能正在处理耗时操作，请稍后刷新重试");
    }
    throw error;
  }
}

async function loadFiles() {
  const [{ files }, listed] = await Promise.all([
    invoke("list_files"),
    invoke("wb_project_list").catch(() => ({ projects: [] })),
  ]);
  state.files = files;
  state.complexes = Array.isArray(listed?.projects)
    ? listed.projects.filter((project) => project.kind !== "simple")
    : [];
  const complexIds = new Set(state.complexes.map((project) => project.id));
  for (const id of [...state.resources.keys()]) {
    if (!complexIds.has(id)) state.resources.delete(id);
  }
  for (const project of state.complexes) {
    if (state.expanded.has(project.id)) await loadComplexResources(project.id);
  }
  for (const file of state.files) {
    if (!state.docs.has(file.id)) continue;
    if (state.docs.get(file.id).revision !== file.revision) state.docs.delete(file.id);
  }
  if (state.selected !== null) {
    if (state.selected.kind === "complex") {
      if (!state.complexes.some((project) => project.id === state.selected.fileId)) state.selected = null;
    } else if (!state.files.some((file) => file.id === state.selected.fileId)) {
      state.selected = null;
    }
  }
}

async function loadDoc(id) {
  if (state.docs.has(id)) return state.docs.get(id);
  const doc = await invoke("get_file", { id });
  state.docs.set(id, doc);
  return doc;
}

function selectedFile() {
  if (state.selected === null || state.selected.kind === "complex") return null;
  return state.files.find((file) => file.id === state.selected.fileId) ?? null;
}

function selectedComplex() {
  if (state.selected?.kind !== "complex") return null;
  return state.complexes.find((project) => project.id === state.selected.fileId) ?? null;
}

function selectedPage() {
  if (state.selected?.kind !== "page") return null;
  const doc = state.docs.get(state.selected.fileId);
  return doc?.pages.find((page) => page.name === state.selected.page) ?? null;
}

function selectedTable() {
  if (state.selected?.kind !== "table") return null;
  const doc = state.docs.get(state.selected.fileId);
  return (doc?.tables ?? []).find((table) => table.tableId === state.selected.tableId) ?? null;
}

// ---------- 项目树 ----------

function projectRow(file) {
  const expanded = state.expanded.has(file.id);
  // 只有「项目本身被选中」才高亮；选中页面时项目行只保持展开态。
  const selected = state.selected?.kind === "project" && state.selected.fileId === file.id;
  return `
    <div class="row${selected ? " selected" : ""}${expanded ? " expanded" : ""}"
         role="treeitem" tabindex="0"
         data-kind="project" data-id="${escapeHtml(file.id)}"
         aria-expanded="${expanded}" aria-selected="${selected}">
      <button class="row-chevron" type="button" data-action="toggle" aria-label="${
        expanded ? "收起" : "展开"
      } ${escapeHtml(file.name)}">${ICONS.chevron}</button>
      <span class="row-icon">${ICONS.folder}</span>
      <span class="row-title" title="${escapeHtml(file.name)}">${escapeHtml(file.name)}${
        file.visibility === "public" ? '<span class="row-tag">公共</span>' : ""
      }</span>
      <span class="row-meta">${file.pages} 页${file.tableCount ? ` · ${file.tableCount} 表` : ""}</span>
      <span class="row-actions">
        <button class="icon-btn" type="button" data-action="publish" title="发布应用工程" aria-label="发布 ${escapeHtml(
          file.name,
        )}">${ICONS.publish}</button>
        <button class="icon-btn" type="button" data-action="export" title="${file.svelte === true ? "下载源码 ZIP" : "导出 .wxui"}" aria-label="${file.svelte === true ? "下载源码" : "导出"} ${escapeHtml(
          file.name,
        )}">${ICONS.download}</button>
        <button class="icon-btn" type="button" data-action="rename" title="修改项目信息" aria-label="修改项目信息 ${escapeHtml(
          file.name,
        )}">${ICONS.pencil}</button>
        ${
          file.synthetic === true
            ? `<button class="icon-btn danger" type="button" data-action="delete" disabled title="旧 pages 的兼容视图不能删除" aria-label="兼容视图不能删除">${ICONS.trash}</button>`
            : `<button class="icon-btn danger" type="button" data-action="delete" title="删除项目" aria-label="删除 ${escapeHtml(
                file.name,
              )}">${ICONS.trash}</button>`
        }
      </span>
    </div>`;
}

function pageRow(file, page) {
  const selected = state.selected?.kind === "page" && state.selected.page === page.name;
  return `
    <div class="row${selected ? " selected" : ""}" role="treeitem" tabindex="0"
         aria-selected="${selected}"
         data-kind="page" data-id="${escapeHtml(file.id)}" data-page="${escapeHtml(page.name)}">
      <span class="row-icon">${ICONS.page}</span>
      <span class="row-title" title="${escapeHtml(page.title ?? page.name)}">${escapeHtml(
        page.title ?? page.name,
      )}</span>
      <span class="row-meta">${escapeHtml(page.name)}</span>
      <span class="row-actions">
        <button class="icon-btn" type="button" data-action="edit" title="在编辑器里打开" aria-label="编辑 ${escapeHtml(
          page.title ?? page.name,
        )}">${ICONS.external}</button>
        <button class="icon-btn" type="button" data-action="rename-page" title="重命名页面" aria-label="重命名 ${escapeHtml(
          page.title ?? page.name,
        )}">${ICONS.pencil}</button>
        <button class="icon-btn danger" type="button" data-action="delete-page" title="删除页面" aria-label="删除 ${escapeHtml(
          page.title ?? page.name,
        )}">${ICONS.trash}</button>
      </span>
    </div>`;
}

function tableRow(file, table) {
  const selected =
    state.selected?.kind === "table" && state.selected.fileId === file.id && state.selected.tableId === table.tableId;
  return `
    <div class="row${selected ? " selected" : ""}" role="treeitem" tabindex="0"
         aria-selected="${selected}"
         data-kind="table" data-id="${escapeHtml(file.id)}" data-table="${escapeHtml(table.tableId)}">
      <span class="row-icon">${ICONS.table}</span>
      <span class="row-title" title="${escapeHtml(table.name)}">${escapeHtml(table.name)}</span>
      <span class="row-meta">${escapeHtml(table.key)}</span>
      <span class="row-actions">
        <button class="icon-btn" type="button" data-action="edit-table" title="编辑表设计" aria-label="编辑数据表 ${escapeHtml(
          table.name,
        )}">${ICONS.pencil}</button>
        <button class="icon-btn danger" type="button" data-action="delete-table" title="删除数据表" aria-label="删除数据表 ${escapeHtml(
          table.name,
        )}">${ICONS.trash}</button>
      </span>
    </div>`;
}

function complexRow(project) {
  const expanded = state.expanded.has(project.id);
  const selected =
    state.selected?.kind === "complex" &&
    state.selected.fileId === project.id &&
    !state.selected.group &&
    !state.selected.leaf;
  const complex = project.kind !== "simple";
  return `
    <div class="row complex${selected ? " selected" : ""}${expanded ? " expanded" : ""}"
         role="treeitem" tabindex="0"
         data-kind="complex" data-id="${escapeHtml(project.id)}"
         aria-expanded="${expanded}" aria-selected="${selected}"
         title="${complex ? "复杂项目：需求 → 原型 → 开发 → 发布" : "简单项目：页面 + 数据表"}">
      <button class="row-chevron" type="button" data-action="toggle-complex" aria-label="${
        expanded ? "收起" : "展开"
      } ${escapeHtml(project.title || project.id)}">${ICONS.chevron}</button>
      <span class="row-icon">${complex ? ICONS.complex : ICONS.folder}</span>
      <span class="row-title" title="${escapeHtml(project.title || project.id)}">${escapeHtml(
        project.title || project.id,
      )}</span>
      <span class="row-meta">${complex ? "复杂" : "简单"}</span>
      <span class="row-actions">
        <button class="icon-btn" type="button" data-action="publish" title="发布项目" aria-label="发布 ${escapeHtml(
          project.title || project.id,
        )}">${ICONS.publish}</button>
        <button class="icon-btn" type="button" data-action="export" title="导出 .wxui" aria-label="导出 ${escapeHtml(
          project.title || project.id,
        )}">${ICONS.download}</button>
        <button class="icon-btn" type="button" data-action="rename" title="重命名项目" aria-label="重命名 ${escapeHtml(
          project.title || project.id,
        )}">${ICONS.pencil}</button>
        <button class="icon-btn danger" type="button" data-action="delete" title="删除项目登记" aria-label="删除 ${escapeHtml(
          project.title || project.id,
        )}">${ICONS.trash}</button>
      </span>
    </div>`;
}

function simpleGroupRow(file, group, label, icon) {
  const kind = group === "pages" ? "simple-pages" : "simple-tables";
  const selected = state.selected?.kind === kind && state.selected.fileId === file.id;
  return `
    <div class="row simple-group${selected ? " selected" : ""}" role="treeitem" tabindex="0"
         data-kind="simple-group" data-id="${escapeHtml(file.id)}" data-group="${escapeHtml(group)}"
         aria-selected="${selected}">
      <span class="row-icon">${icon}</span>
      <span class="row-title">${escapeHtml(label)}</span>
    </div>`;
}

async function loadComplexResources(projectId) {
  if (state.resources.has(projectId)) return state.resources.get(projectId);
  let data = { pages: [], tables: [], backend: { flows: [] } };
  try {
    data = await invoke("wb_project_resources", { project_id: projectId });
  } catch {
    // 资源快照只是导航增强，取不到就仍显示空分组。
  }
  state.resources.set(projectId, data);
  return data;
}

function complexLeafRow(project, tab, group, icon, label, leaf) {
  const selected =
    state.selected?.kind === "complex" &&
    state.selected.fileId === project.id &&
    state.selected.tab === tab &&
    state.selected.group === group &&
    state.selected.leaf === leaf;
  return `
    <div class="row complex-child complex-leaf${selected ? " selected" : ""}" role="treeitem" tabindex="0"
         data-kind="complex-child" data-id="${escapeHtml(project.id)}" data-tab="${escapeHtml(tab)}"
         data-group="${escapeHtml(group)}" data-leaf="${escapeHtml(leaf)}" aria-selected="${selected}">
      <span class="row-icon">${icon}</span>
      <span class="row-title" title="${escapeHtml(label)}">${escapeHtml(label)}</span>
    </div>`;
}

function complexChildRow(project, tab, group, label, icon) {
  const selected =
    state.selected?.kind === "complex" &&
    state.selected.fileId === project.id &&
    state.selected.tab === tab &&
    state.selected.group === group &&
    !state.selected.leaf;
  return `
    <div class="row complex-child${selected ? " selected" : ""}" role="treeitem" tabindex="0"
         data-kind="complex-child" data-id="${escapeHtml(project.id)}" data-tab="${escapeHtml(tab)}"
         data-group="${escapeHtml(group)}" aria-selected="${selected}">
      <span class="row-icon">${icon}</span>
      <span class="row-title">${escapeHtml(label)}</span>
    </div>`;
}

function complexGroupItem(groupRow, leaves) {
  const body = leaves.length === 0 ? groupRow : `${groupRow}<ul class="children" role="group">${leaves}</ul>`;
  return `<li class="tree-group" role="none">${body}</li>`;
}

function renderTree() {
  const tree = $("tree");
  const simple = state.files
    .map((file) => {
      const expanded = state.expanded.has(file.id);
      const doc = state.docs.get(file.id);
      const pages = Array.isArray(doc?.pages) ? doc.pages : [];
      const tables = Array.isArray(doc?.tables) ? doc.tables : [];
      const children = expanded
        ? `${simpleGroupRow(file, "pages", `页面 (${pages.length})`, ICONS.page)}${simpleGroupRow(
            file,
            "tables",
            `数据表 (${tables.length})`,
            ICONS.table,
          )}`
        : "";
      return `<li class="tree-group" role="none">${projectRow(file)}${
        children === "" ? "" : `<ul class="children" role="group">${children}</ul>`
      }</li>`;
    })
    .join("");
  const complex = state.complexes
    .map((project) => {
      const expanded = state.expanded.has(project.id);
      const resource = state.resources.get(project.id) || {
        pages: [],
        tables: [],
        backend: { flows: [] },
      };
      const pages = Array.isArray(resource.pages) ? resource.pages : [];
      const showPages =
        project.headless !== true && project.self_hosted_ui !== true;
      const pageLeaves = showPages
        ? pages
            .map((page) =>
              `<li role="none">${complexLeafRow(project, "prototype", "页面", ICONS.page, page.title || page.name, page.name)}</li>`,
            )
            .join("")
        : "";
      // 复杂项目的树只导航工作台阶段：需求、页面。数据表/后端不在这里伪装成
      // 可点击分组（它们没有对应的工作台页面，避免点开落到开发票据表）。
      const entries = [
        complexGroupItem(complexChildRow(project, "requirement", "需求", "需求", ICONS.spec), ""),
        ...(showPages
          ? [
              complexGroupItem(
                complexChildRow(project, "prototype", "页面", pages.length > 0 ? `页面 (${pages.length})` : "页面", ICONS.page),
                pageLeaves,
              ),
            ]
          : []),
      ].join("");
      const children = expanded ? `<ul class="children" role="group">${entries}</ul>` : "";
      return `<li class="tree-group" role="none">${complexRow(project)}${children}</li>`;
    })
    .join("");
  tree.innerHTML = `${complex}${simple}`;
  $("tree-empty").hidden = state.files.length + state.complexes.length > 0;
}

// ---------- 主窗口 ----------

function renderCrumbs() {
  const editButton = $("stage-edit");
  editButton.hidden = true;
  const complex = selectedComplex();
  if (complex !== null) {
    const tabLabels = {
      requirement: "需求",
      prototype: "原型设计",
      development: "开发",
      release: "发布",
    };
    $("crumbs").innerHTML = `${escapeHtml(complex.title || complex.id)}<span aria-hidden="true">/</span><strong>${escapeHtml(
      tabLabels[state.selected.tab] || "需求",
    )}</strong>`;
    return;
  }
  const file = selectedFile();
  const page = selectedPage();
  const table = selectedTable();
  if (file === null) {
    $("crumbs").innerHTML = "<span>未选择项目</span>";
    return;
  }
  const simpleGroupLabel =
    state.selected?.kind === "simple-pages"
      ? "页面"
      : state.selected?.kind === "simple-tables"
        ? "数据表"
        : null;
  if (simpleGroupLabel !== null) {
    $("crumbs").innerHTML = `${escapeHtml(file.name)}<span aria-hidden="true">/</span><strong>${simpleGroupLabel}</strong>`;
    return;
  }
  const trail = [escapeHtml(file.name)];
  if (page !== null) {
    trail.push(`<strong>${escapeHtml(page.title ?? page.name)}</strong>`);
    editButton.hidden = false;
    editButton.title = `在编辑器里编辑「${page.title ?? page.name}」`;
    editButton.setAttribute("aria-label", `编辑当前页面 ${page.title ?? page.name}`);
  }
  if (table !== null) trail.push(`<strong>${escapeHtml(table.name)}</strong>`);
  if (state.designer?.isNew && state.selected?.kind === "table") trail.push("<strong>新建数据表</strong>");
  $("crumbs").innerHTML = trail.join('<span aria-hidden="true">/</span>');
}

function showEmpty() {
  $("complex-frame").hidden = true;
  $("stage-body").classList.remove("is-complex");
  $("overview").hidden = true;
  $("preview").hidden = true;
  $("stage-empty").hidden = false;
}

function showOverview(file) {
  $("complex-frame").hidden = true;
  $("stage-body").classList.remove("is-complex");
  $("stage-empty").hidden = true;
  $("preview").hidden = true;
  const panel = $("overview");
  panel.classList.remove("overview-clean");
  panel.classList.remove("overview-designer");
  panel.hidden = false;
  const doc = state.docs.get(file.id);
  const tables = Array.isArray(doc?.tables) ? doc.tables : [];
  const pages = Array.isArray(doc?.pages) ? doc.pages : [];
  const isPublic = file.visibility === "public";
  panel.innerHTML = `
    <div class="overview-head">
      <div class="overview-identity">
        <h2>${escapeHtml(file.name)}</h2>
        <p>项目 <code>${escapeHtml(file.id)}</code>${isPublic ? ' <span class="badge-public">公共项目</span>' : ""}</p>
      </div>
      <span class="overview-actions">
        ${file.svelte === true ? '<button type="button" class="btn" data-overview-action="download-source">下载源码</button>' : ""}
        <button type="button" class="btn overview-edit" data-overview-action="edit-project">修改项目信息</button>
      </span>
    </div>
    <dl class="overview-stats">
      <div><dt>页面</dt><dd>${file.pages}</dd></div>
      <div><dt>数据表</dt><dd>${tables.length}</dd></div>
      <div><dt>更新时间</dt><dd>${fmtTime(file.updatedAt)}</dd></div>
    </dl>
    <section class="overview-section" data-project-settings>
      <h3>项目设置</h3>
      <label class="check-row">
        <input type="checkbox" data-project-public ${isPublic ? "checked" : ""} />
        <span>公共项目（其他项目可以查看并复制本项目的表；修改不跟随已复制出去的副本）</span>
      </label>
    </section>
    <section class="overview-section" data-tables-section>
      <div class="section-head">
        <h3>数据表</h3>
        <span class="section-actions">
          <button type="button" class="icon-btn overview-icon-btn" data-overview-action="new-table" title="新建数据表" aria-label="新建数据表">${ICONS.plus}</button>
          <button type="button" class="icon-btn overview-icon-btn" data-overview-action="copy-public-table" title="从公共项目复制" aria-label="从公共项目复制数据表">${ICONS.copy}</button>
        </span>
      </div>
      ${
        tables.length === 0
          ? '<p class="empty-note">还没有数据表；点右上角 + 新建，或从公共项目复制。</p>'
          : `<ul class="overview-list">${tables
              .map(
                (table) => `<li class="overview-row" data-overview-table="${escapeHtml(table.tableId)}">
                  <button type="button" class="overview-main" data-overview-action="edit-table" data-table-id="${escapeHtml(
                    table.tableId,
                  )}">
                    <strong>${escapeHtml(table.name)}</strong>
                    <code>${escapeHtml(table.key)}</code>
                    <span>${(table.fields ?? []).length} 字段 · v${table.schemaVersion ?? 1}${
                      table.softDelete?.enabled === true ? " · 软删除" : ""
                    }</span>
                  </button>
                  <button type="button" class="icon-btn overview-icon-btn danger" data-overview-action="delete-table" data-table-id="${escapeHtml(
                    table.tableId,
                  )}" title="删除数据表" aria-label="删除数据表 ${escapeHtml(table.name)}">${ICONS.trash}</button>
                </li>`,
              )
              .join("")}</ul>`
      }
    </section>
    <section class="overview-section" data-pages-section>
      <div class="section-head">
        <h3>页面</h3>
        <span class="section-actions">
          <button type="button" class="icon-btn overview-icon-btn" data-overview-action="new-page" title="新建页面" aria-label="新建页面">${ICONS.plus}</button>
        </span>
      </div>
      ${
        pages.length === 0
          ? '<p class="empty-note">还没有页面；点右上角 + 新建。</p>'
          : `<ul class="overview-list">${pages
              .map(
                (page) => `<li class="overview-row"><button type="button" class="overview-main" data-overview-action="open-page" data-page="${escapeHtml(
                  page.name,
                )}"><strong>${escapeHtml(page.title ?? page.name)}</strong><code>${escapeHtml(page.name)}</code></button>
                  <button type="button" class="icon-btn overview-icon-btn danger" data-overview-action="delete-page" data-page="${escapeHtml(
                    page.name,
                  )}" title="删除页面" aria-label="删除页面 ${escapeHtml(page.title ?? page.name)}">${ICONS.trash}</button>
                </li>`,
              )
              .join("")}</ul>`
      }
    </section>
  `;
}

function renderSimpleGroup(file, group) {
  $("complex-frame").hidden = true;
  $("stage-body").classList.remove("is-complex");
  $("preview").hidden = true;
  $("stage-empty").hidden = true;
  const panel = $("overview");
  panel.classList.add("overview-clean");
  panel.classList.remove("overview-designer");
  panel.hidden = false;
  const doc = state.docs.get(file.id);
  const pages = Array.isArray(doc?.pages) ? doc.pages : [];
  const tables = Array.isArray(doc?.tables) ? doc.tables : [];
  if (group === "pages") {
    panel.innerHTML = `
      <div class="overview-head">
        <div class="overview-identity">
          <h2>页面</h2>
        </div>
        <div class="overview-actions">
          <button type="button" class="icon-btn overview-icon-btn" data-overview-action="new-page" title="新建页面" aria-label="新建页面">${ICONS.plus}</button>
        </div>
      </div>
      <section class="overview-section" data-pages-section>
        ${
          pages.length === 0
            ? '<p class="empty-note">还没有页面；点右上角 + 新建。</p>'
            : `<ul class="overview-list">${pages
                .map(
                  (page) => `<li class="overview-row">
                    <button type="button" class="overview-main" data-overview-action="open-page" data-page="${escapeHtml(
                      page.name,
                    )}">
                      <strong>${escapeHtml(page.title ?? page.name)}</strong>
                      ${
                        page.name && page.name !== (page.title ?? page.name)
                          ? `<code>${escapeHtml(page.name)}</code>`
                          : ""
                      }
                    </button>
                    <button type="button" class="icon-btn overview-icon-btn" data-overview-action="edit-page" data-page="${escapeHtml(
                      page.name,
                    )}" title="在编辑器里打开" aria-label="编辑 ${escapeHtml(page.title ?? page.name)}">${ICONS.external}</button>
                    <button type="button" class="icon-btn overview-icon-btn" data-overview-action="rename-page" data-page="${escapeHtml(
                      page.name,
                    )}" title="重命名页面" aria-label="重命名 ${escapeHtml(page.title ?? page.name)}">${ICONS.pencil}</button>
                    <button type="button" class="icon-btn overview-icon-btn danger" data-overview-action="delete-page" data-page="${escapeHtml(
                      page.name,
                    )}" title="删除页面" aria-label="删除页面 ${escapeHtml(page.title ?? page.name)}">${ICONS.trash}</button>
                  </li>`,
                )
                .join("")}</ul>`
        }
      </section>`;
    return;
  }
  panel.innerHTML = `
    <div class="overview-head">
      <div class="overview-identity">
        <h2>数据表</h2>
      </div>
      <div class="overview-actions">
        <button type="button" class="icon-btn overview-icon-btn" data-overview-action="copy-public-table" title="从公共项目复制" aria-label="从公共项目复制数据表">${ICONS.copy}</button>
        <button type="button" class="icon-btn overview-icon-btn" data-overview-action="new-table" title="新建数据表" aria-label="新建数据表">${ICONS.plus}</button>
      </div>
    </div>
    <section class="overview-section" data-tables-section>
      ${
        tables.length === 0
          ? '<p class="empty-note">还没有数据表；点右上角 + 新建。</p>'
          : `<ul class="overview-list">${tables
              .map(
                (table) => `<li class="overview-row">
                  <button type="button" class="overview-main" data-overview-action="edit-table" data-table-id="${escapeHtml(
                    table.tableId,
                  )}">
                    <strong>${escapeHtml(table.name)}</strong>
                    ${
                      table.key && table.key !== table.name
                        ? `<code>${escapeHtml(table.key)}</code>`
                        : ""
                    }
                    <span>${(table.fields ?? []).length} 字段 · v${table.schemaVersion ?? 1}</span>
                  </button>
                  <button type="button" class="icon-btn overview-icon-btn danger" data-overview-action="delete-table" data-table-id="${escapeHtml(
                    table.tableId,
                  )}" title="删除数据表" aria-label="删除数据表 ${escapeHtml(table.name)}">${ICONS.trash}</button>
                </li>`,
              )
              .join("")}</ul>`
      }
    </section>`;
}

function showBlank(page, seq) {
  if (seq !== undefined && seq !== stageSeq) return;
  $("complex-frame").hidden = true;
  $("stage-body").classList.remove("is-complex");
  $("preview").hidden = true;
  $("overview").hidden = true;
  $("stage-empty").hidden = false;
  $("stage-empty").innerHTML = `
    <strong>这一页还没有内容</strong>
    <span>展开左侧项目，点页面行尾的编辑图标或双击页面进画布。</span>`;
}

async function renderPreview(file, page, seq) {
  if (seq !== stageSeq) return;
  $("complex-frame").hidden = true;
  $("stage-body").classList.remove("is-complex");
  $("stage-empty").hidden = true;
  $("overview").hidden = true;
  const frame = $("preview");
  if (file.svelte === true) {
    // Svelte 页面由浏览器编辑器内编译预览；简单项目不依赖 Vite/Node，也不需要 package.json。
    openEditor(file.id, page.name);
    return;
  }
  // 没有组件的页面是合法的空文档：直接给空态，不走渲染、不报错。
  const components = Array.isArray(page.snapshot?.components) ? page.snapshot.components : [];
  if (components.length === 0) {
    showBlank(page, seq);
    return;
  }
  // 预览页由宿主的 /plugin-ui 静态文件服务托管；页面数据与导入组件走插件
  // RPC，capability.invoke / PluginView 直接用宿主同源会话，不再依赖预览端口。
  const preview = new URL("preview/host.html", document.baseURI);
  preview.searchParams.set("file", file.id);
  preview.searchParams.set("__wx_page", page.name);
  if (seq !== stageSeq) return;
  frame.hidden = false;
  frame.removeAttribute("srcdoc");
  frame.src = preview.toString();
}

function renderComplexStage(project) {
  stageSeq += 1;
  $("overview").hidden = true;
  $("preview").hidden = true;
  $("stage-empty").hidden = true;
  $("stage-body").classList.add("is-complex");
  const frame = $("complex-frame");
  const query = new URLSearchParams({
    embed: "1",
    project: project.id,
    tab: state.selected.tab || "requirement",
  });
  if (state.selected.action === "publish") query.set("publish", "1");
  const next = `workbench.html?${query.toString()}`;
  frame.hidden = false;
  if (frame.getAttribute("src") !== next) frame.setAttribute("src", next);
}

async function renderStage() {
  const seq = (stageSeq += 1);
  renderCrumbs();
  const complex = selectedComplex();
  if (complex !== null) {
    renderComplexStage(complex);
    return;
  }
  const file = selectedFile();
  if (file === null) {
    showEmpty();
    return;
  }
  const page = selectedPage();
  if (page !== null) {
    await renderPreview(file, page, seq);
    return;
  }
  if (state.selected?.kind === "table") {
    renderTableDesigner(file);
    return;
  }
  if (state.selected?.kind === "simple-pages" || state.selected?.kind === "simple-tables") {
    renderSimpleGroup(file, state.selected.kind === "simple-pages" ? "pages" : "tables");
    return;
  }
  showOverview(file);
}

function formDialog({ title, submit = "确定", fields }) {
  return new Promise((resolve) => {
    const dialog = $("form-dialog");
    $("form-title").textContent = title;
    $("form-submit").textContent = submit;
    const renderCheckbox = (field) =>
      `<label class="check-row field-checkbox" data-field="${field.name}"${
        field.hint ? ` title="${escapeHtml(field.hint)}"` : ""
      }>
        <input id="field-${field.name}" name="${field.name}" type="checkbox" ${
          field.value === true ? "checked" : ""
        } />
        <span>${escapeHtml(field.label)}</span>
        ${
          field.hint
            ? `<span class="field-hint" title="${escapeHtml(field.hint)}" aria-label="${escapeHtml(field.hint)}">?</span>`
            : ""
        }
      </label>`;
    const renderField = (field) =>
      field.type === "select"
        ? `<div class="field" data-field="${field.name}">
            <label for="field-${field.name}">${escapeHtml(field.label)}</label>
            <select id="field-${field.name}" name="${field.name}">
              ${(field.options ?? [])
                .map(
                  (option) =>
                    `<option value="${escapeHtml(option.value)}" ${
                      option.value === field.value ? "selected" : ""
                    }>${escapeHtml(option.label)}</option>`,
                )
                .join("")}
            </select>
          </div>`
        : `
      <div class="field" data-field="${field.name}">
        <label for="field-${field.name}">${escapeHtml(field.label)}</label>
        <input id="field-${field.name}" name="${field.name}" value="${escapeHtml(
          field.value ?? "",
        )}" placeholder="${escapeHtml(field.placeholder ?? "")}" maxlength="${
          field.maxlength ?? 120
        }" ${field.required === false ? "" : "required"} />
      </div>`;
    const groups = [];
    for (let index = 0; index < fields.length; ) {
      const field = fields[index];
      if (field.type !== "checkbox") {
        groups.push(renderField(field));
        index += 1;
        continue;
      }
      const options = [];
      while (index < fields.length && fields[index].type === "checkbox") {
        options.push(renderCheckbox(fields[index]));
        index += 1;
      }
      groups.push(`<div class="check-row-group">${options.join("")}</div>`);
    }
    $("form-body").innerHTML = groups.join("");

    const readValues = (form) => {
      const data = Object.fromEntries(new FormData(form).entries());
      const values = {};
      for (const field of fields) {
        values[field.name] =
          field.type === "checkbox"
            ? Object.prototype.hasOwnProperty.call(data, field.name)
            : String(data[field.name] ?? "").trim();
      }
      return values;
    };
    const syncVisibility = () => {
      const form = dialog.querySelector("form");
      if (form === null) return;
      const values = readValues(form);
      for (const field of fields) {
        if (typeof field.showIf !== "function") continue;
        const node = dialog.querySelector(`[data-field="${field.name}"]`);
        if (node !== null) node.hidden = !field.showIf(values);
      }
    };
    const cleanup = () => {
      dialog.removeEventListener("close", onClose);
      dialog.removeEventListener("submit", onSubmit);
      dialog.removeEventListener("change", syncVisibility);
      $("form-cancel").removeEventListener("click", onCancel);
    };
    const finish = (value) => {
      cleanup();
      resolve(value);
    };
    const onCancel = () => closeDialog(dialog);
    const onClose = () => finish(null);
    const onSubmit = (event) => {
      event.preventDefault();
      const values = readValues(event.target);
      cleanup();
      closeDialog(dialog);
      resolve(values);
    };
    dialog.addEventListener("close", onClose);
    dialog.addEventListener("submit", onSubmit);
    dialog.addEventListener("change", syncVisibility);
    $("form-cancel").addEventListener("click", onCancel);
    syncVisibility();
    openDialog(dialog);
    dialog.querySelector("input")?.focus();
  });
}

function confirmDialog({ title, text, ok = "删除" }) {
  return new Promise((resolve) => {
    const dialog = $("confirm-dialog");
    $("confirm-title").textContent = title;
    $("confirm-text").textContent = text;
    $("confirm-ok").textContent = ok;
    const cleanup = () => {
      dialog.removeEventListener("close", onClose);
      dialog.removeEventListener("submit", onSubmit);
      $("confirm-cancel").removeEventListener("click", onCancel);
    };
    const finish = (value) => {
      cleanup();
      resolve(value);
    };
    const onCancel = () => closeDialog(dialog);
    const onClose = () => finish(false);
    const onSubmit = (event) => {
      event.preventDefault();
      cleanup();
      closeDialog(dialog);
      resolve(true);
    };
    dialog.addEventListener("close", onClose);
    dialog.addEventListener("submit", onSubmit);
    $("confirm-cancel").addEventListener("click", onCancel);
    openDialog(dialog);
  });
}

/** 导入撞上已有项目：覆盖 / 导入副本 / 取消。 */
function importDialog(name) {
  return new Promise((resolve) => {
    const dialog = $("import-dialog");
    $("import-text").textContent = `已存在「${name}」。覆盖会替换它的页面内容，版本历史保留；导入副本会新建一个同名项目。`;
    const cleanup = () => {
      $("import-cancel").removeEventListener("click", onCancel);
      $("import-copy").removeEventListener("click", onCopy);
      $("import-overwrite").removeEventListener("click", onOverwrite);
      dialog.removeEventListener("close", onClose);
    };
    const finish = (value) => {
      cleanup();
      closeDialog(dialog);
      resolve(value);
    };
    const onCancel = () => finish(null);
    const onCopy = () => finish("copy");
    const onOverwrite = () => finish("overwrite");
    const onClose = () => {
      cleanup();
      resolve(null);
    };
    $("import-cancel").addEventListener("click", onCancel);
    $("import-copy").addEventListener("click", onCopy);
    $("import-overwrite").addEventListener("click", onOverwrite);
    dialog.addEventListener("close", onClose);
    openDialog(dialog);
  });
}

// ---------- 发布 ----------

let publishFileId = null;
let publishIcon = "";

function setPickedIconName(name) {
  const label = $("publish-icon-picked");
  if (!label) return;
  const hasFile = typeof name === "string" && name !== "";
  label.textContent = hasFile ? name : "未选择文件";
  label.classList.toggle("has-file", hasFile);
}

function renderPublishPlatforms(selected) {
  const chosen = new Set(selected ?? []);
  $("publish-platforms").innerHTML = PUBLISH_PLATFORMS.map(
    (platform) =>
      `<label><input type="checkbox" value="${escapeHtml(platform)}" ${
        chosen.has(platform) ? "checked" : ""
      } /> ${escapeHtml(platform)}</label>`,
  ).join("");
}

function renderPublishEntryPages(pages, selected) {
  const select = $("publish-entry-page");
  const options = pages
    .filter((page) => typeof page?.name === "string" && page.name !== "")
    .map(
      (page) =>
        `<option value="${escapeHtml(page.name)}">${escapeHtml(
          page.title || page.name,
        )}（${escapeHtml(page.name)}）</option>`,
    );
  select.innerHTML = options.length > 0 ? options.join("") : `<option value="">（还没有页面）</option>`;
  select.disabled = options.length === 0;
  if (typeof selected === "string" && pages.some((page) => page.name === selected)) {
    select.value = selected;
  } else if (pages[0]?.name) {
    select.value = pages[0].name;
  }
}

function readPublishMeta() {
  const platforms = [...document.querySelectorAll("#publish-platforms input[type=checkbox]:checked")].map(
    (el) => el.value,
  );
  return {
    id: $("publish-id").value.trim(),
    name: $("publish-name").value.trim(),
    version: $("publish-version").value.trim(),
    desc: $("publish-desc").value.trim(),
    icon: publishIcon,
    entryPage: $("publish-entry-page")?.value ?? "",
    platforms,
  };
}

function readPublishTarget() {
  const kind = $("publish-target-kind").value;
  const target = { kind };
  if (kind === "local") {
    const path = $("publish-target-path").value.trim();
    if (path !== "") target.path = path;
  } else {
    const repo = $("publish-target-repo").value.trim();
    const branch = $("publish-target-branch").value.trim();
    if (repo !== "") target.repo = repo;
    if (branch !== "") target.branch = branch;
    target.official = $("publish-target-official").checked;
  }
  return target;
}

function syncPublishTargetFields() {
  const kind = $("publish-target-kind").value;
  $("publish-target-local").hidden = kind !== "local";
  $("publish-target-remote").hidden = kind === "local";
}

function targetLabel(target) {
  if (!target) return "未选择";
  if (target.kind === "local") return `本地 ${target.path ?? "(store 配置)"}`;
  const official = target.official === false ? "（Fork + PR）" : "（官方直接提交）";
  return `${target.kind === "github" ? "GitHub" : "Gitee"} ${target.repo ?? "(store 配置)"}@${target.branch ?? "main"}${official}`;
}

function renderPublishPlan(plan) {
  const host = $("publish-plan");
  host.classList.toggle("error", !plan.ok);
  const lines = [plan.ok ? "检查通过" : "检查未通过"];
  if (plan.publish) {
    const publish = plan.publish;
    lines.push(`发布目标：${targetLabel(publish.target)}`);
    lines.push(`已有版本：${publish.existingVersion ?? "（首次发布）"}`);
    lines.push(`下一版本：${publish.nextVersion ?? "—"}${publish.autoBumped ? "（自动 patch+1）" : ""}`);
  }
  if (typeof plan.app?.entryPage === "string" && plan.app.entryPage !== "") {
    lines.push(`入口页面：${plan.app.entryPage}`);
  }
  if (Array.isArray(plan.platforms) && plan.platforms.length > 0) {
    lines.push(`目标平台（交集）：${plan.platforms.join(", ")}`);
  } else if (Array.isArray(plan.targetPlatforms) && plan.targetPlatforms.length > 0) {
    lines.push(`目标平台：${plan.targetPlatforms.join(", ")}`);
  }
  if (Array.isArray(plan.dependencies) && plan.dependencies.length > 0) {
    lines.push("依赖组件：");
    for (const dep of plan.dependencies) {
      lines.push(
        `  - ${dep.id}@${dep.version} [${(dep.platforms ?? []).join(", ") || "未知平台"}]`,
      );
    }
  }
  if (Array.isArray(plan.flows) && plan.flows.length > 0) {
    lines.push("随包 flow：");
    for (const flow of plan.flows) {
      lines.push(`  - ${flow.id}@${flow.version}`);
    }
  }
  if (Array.isArray(plan.hostDependencies) && plan.hostDependencies.length > 0) {
    lines.push(`宿主提供（不打包）：${plan.hostDependencies.join("、")}`);
  }
  if (Array.isArray(plan.errors) && plan.errors.length > 0) {
    lines.push("缺项 / 错误：");
    for (const error of plan.errors) lines.push(`  - ${error}`);
  }
  host.textContent = lines.join("\n");
}

async function refreshPublishPlan() {
  if (publishFileId === null) return;
  const meta = readPublishMeta();
  try {
    // 前端只传参数；描述符/依赖/flow 定义由服务端装配。
    const plan = await invoke("publish_plan", {
      id: publishFileId,
      app: meta,
      target: readPublishTarget(),
    });
    if (typeof plan.publish?.nextVersion === "string" && plan.publish.nextVersion !== "") {
      $("publish-version").value = plan.publish.nextVersion;
    }
    renderPublishPlan(plan);
  } catch (error) {
    const host = $("publish-plan");
    host.classList.add("error");
    host.textContent = error instanceof Error ? error.message : String(error);
  }
}

async function openPublishDialog(file) {
  publishFileId = file.id;
  try {
    const [info, doc] = await Promise.all([
      invoke("get_app_meta", { id: file.id }),
      loadDoc(file.id).catch(() => ({ pages: [] })),
    ]);
    const app = info.app ?? {};
    publishIcon = typeof app.icon === "string" ? app.icon : "";
    $("publish-icon").value = "";
    setPickedIconName("");
    $("publish-id").value = app.id ?? "";
    $("publish-name").value = app.name ?? "";
    $("publish-version").value = app.version ?? "";
    $("publish-desc").value = app.desc ?? "";
    $("publish-icon-name").textContent = publishIcon ? `当前图标：${publishIcon}` : "未设置";
    renderPublishEntryPages(
      Array.isArray(doc.pages) ? doc.pages : [],
      typeof app.entryPage === "string" ? app.entryPage : "",
    );
    renderPublishPlatforms(Array.isArray(app.platforms) ? app.platforms : []);
    $("publish-target-kind").value = "local";
    $("publish-target-path").value = "";
    $("publish-target-repo").value = "";
    $("publish-target-branch").value = "main";
    $("publish-target-official").checked = true;
    syncPublishTargetFields();
    $("publish-plan").className = "publish-plan";
    $("publish-plan").textContent = "检查中…";
    openDialog($("publish-dialog"));
    await refreshPublishPlan();
  } catch (error) {
    fail(error);
  }
}

async function savePublishMeta() {
  if (publishFileId === null) return;
  const meta = readPublishMeta();
  try {
    const saved = await invoke("save_app_meta", { id: publishFileId, app: meta });
    publishIcon = saved.app?.icon ?? publishIcon;
    $("publish-icon-name").textContent = publishIcon ? `当前图标：${publishIcon}` : "未设置";
    await refresh();
    await refreshPublishPlan();
    toast("已保存应用元数据", "success");
  } catch (error) {
    const host = $("publish-plan");
    host.classList.add("error");
    host.textContent = error instanceof Error ? error.message : String(error);
    fail(error);
  }
}

async function waitForPublishTask(taskId, host, label) {
  const deadline = Date.now() + 30 * 60 * 1000;
  for (;;) {
    if (Date.now() > deadline) {
      throw new Error("发布任务超过 30 分钟仍未完成，请稍后在任务列表查看");
    }
    const got = await invoke("wb_tasks_get", { id: taskId });
    const task = got.task ?? {};
    if (task.state === "completed") return task.result ?? {};
    if (task.state === "failed") throw new Error(task.error || "发布失败");
    if (task.state === "interrupted") {
      throw new Error("发布任务被插件重启中断，请重试");
    }
    if (task.state === "cancelled") throw new Error("发布任务已取消");
    if (task.state === "running") host.textContent = `正在构建并发布 ${label}…`;
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}

async function runPublish() {
  if (publishFileId === null) return;
  const meta = readPublishMeta();
  const target = readPublishTarget();
  const button = $("publish-run");
  button.disabled = true;
  const host = $("publish-plan");
  try {
    host.className = "publish-plan";
    host.textContent = "正在检查发布目标与版本…";
    const plan = await invoke("publish_plan", {
      id: publishFileId,
      app: meta,
      target,
    });
    renderPublishPlan(plan);
    if (!plan.ok || !plan.publish?.ok) {
      toast("发布前检查未通过，先处理缺项");
      return;
    }
    host.textContent = `正在构建并发布 ${meta.id}@${plan.publish.nextVersion}（${targetLabel(plan.publish.target)}）…`;
    // 发布输入装配、flow 定义、依赖包解析全部在服务端完成；前端只发起调用。
    const args = {
      id: publishFileId,
      app: meta,
      target,
    };
    const view = await ui.runJob("webxui", "publish", args, {
      timeoutMs: 600000,
      waitMs: 20000,
      onState: (job) => {
        if (job.state === "running") {
          host.textContent = `正在构建并发布 ${meta.id}@${plan.publish.nextVersion}（${targetLabel(plan.publish.target)}）…`;
        }
      },
    });
    if (view.state !== "completed") {
      if (view.state === "interrupted") {
        throw new Error("发布作业被宿主重启中断，请重试");
      }
      throw new Error(view.failure?.detail || `发布未完成（${view.state}）`);
    }
    let info = view.result ?? {};
    if (info && typeof info === "object" && typeof info.$blob === "string") {
      info = JSON.parse(await ui.http.text(`/api/v1/blobs/${encodeURIComponent(info.$blob)}`));
    }
    if (info && typeof info === "object" && info.accepted && typeof info.task_id === "string") {
      host.textContent = `已提交发布任务，正在构建并发布 ${meta.id}@${plan.publish.nextVersion}（${targetLabel(plan.publish.target)}）…`;
      info = await waitForPublishTask(
        info.task_id,
        host,
        `${meta.id}@${plan.publish.nextVersion}（${targetLabel(plan.publish.target)}）`,
      );
    }
    const published = info.result ?? {};
    const where =
      published.mode === "pr"
        ? published.url || `${published.fork}:${published.branch}`
        : published.mode === "direct"
          ? `${published.url || published.target?.repo}@${published.branch}（${String(published.commit ?? "").slice(0, 8)}）`
          : info.target?.path || target.path || "(store 配置)";
    $("publish-version").value = info.version ?? meta.version;
    host.textContent = `已发布 ${info.appId}@${info.version} → ${where}`;
    toast(`已发布 ${info.appId}@${info.version}`, "success");
    await refresh();
  } catch (error) {
    host.classList.add("error");
    host.textContent = error instanceof Error ? error.message : String(error);
    fail(error);
  } finally {
    button.disabled = false;
  }
}

$("publish-cancel").addEventListener("click", () => closeDialog($("publish-dialog")));
$("publish-save").addEventListener("click", () => void savePublishMeta());
$("publish-run").addEventListener("click", () => void runPublish());
for (const id of ["publish-id", "publish-name", "publish-version", "publish-desc", "publish-entry-page"]) {
  $(id).addEventListener("change", () => void refreshPublishPlan());
}
$("publish-platforms").addEventListener("change", () => void refreshPublishPlan());
$("publish-target-kind").addEventListener("change", () => {
  syncPublishTargetFields();
  void refreshPublishPlan();
});
for (const id of [
  "publish-target-path",
  "publish-target-repo",
  "publish-target-branch",
  "publish-target-official",
]) {
  $(id).addEventListener("change", () => void refreshPublishPlan());
}
$("publish-icon").addEventListener("change", async (event) => {
  const file = event.target.files?.[0];
  setPickedIconName(file?.name);
  if (file === undefined || publishFileId === null) return;
  try {
    const uploaded = await ui.uploadBlob(file);
    const asset = await invoke("upload_asset", {
      fileId: publishFileId,
      blob: ui.blobArg(uploaded.id),
      name: file.name,
      mime: file.type || undefined,
    });
    const stored = asset.asset?.stored ?? asset.stored ?? "";
    publishIcon = stored;
    $("publish-icon-name").textContent = publishIcon ? `当前图标：${publishIcon}` : "未设置";
    toast("图标已上传，保存元数据后生效", "success");
  } catch (error) {
    fail(error);
  }
});

// ---------- 数据表设计器 ----------

const FIELD_TYPES = [
  ["text", "单行文本"],
  ["longText", "长文本"],
  ["number", "数字"],
  ["boolean", "布尔"],
  ["date", "日期"],
  ["datetime", "日期时间"],
  ["enum", "枚举"],
  ["file", "文件 URL / 引用"],
];

function blankField() {
  return {
    fieldId: newId("fld"),
    key: "",
    name: "",
    type: "text",
    required: false,
    unique: false,
    visible: true,
    editable: true,
    filterable: true,
    default: "",
    options: [],
    _existing: false,
  };
}

function draftFromTable(table, isNew) {
  const copy = table ? JSON.parse(JSON.stringify(table)) : {};
  const fields = Array.isArray(copy.fields) ? copy.fields : [];
  return {
    tableId: copy.tableId ?? newId("tbl"),
    key: typeof copy.key === "string" ? copy.key : "",
    name: typeof copy.name === "string" ? copy.name : "",
    description: typeof copy.description === "string" ? copy.description : "",
    schemaVersion: copy.schemaVersion ?? 1,
    isNew: isNew === true,
    audit: copy.audit?.enabled !== false,
    softDelete: copy.softDelete?.enabled === true,
    fields: fields.map((field) => ({
      ...field,
      fieldId: field.fieldId ?? newId("fld"),
      required: field.required === true,
      unique: field.unique === true,
      visible: field.visible !== false,
      editable: field.editable !== false,
      filterable: field.filterable !== false,
      integer: field.integer === true,
      default: field.default === undefined || field.default === null ? "" : String(field.default),
      options: Array.isArray(field.options)
        ? field.options.map((option, index) => ({
            ...option,
            value: String(option.value ?? ""),
            label: option.label ?? option.value ?? "",
            order: option.order ?? index,
            disabled: option.disabled === true,
          }))
        : [],
      _existing: true,
    })),
  };
}

function prepareTableDraft(draft) {
  const fields = draft.fields.map((field, index) => {
    const out = { ...field };
    delete out._existing;
    out.fieldId = out.fieldId || newId("fld");
    out.key = String(field.key ?? "").trim();
    out.name = String(field.name ?? "").trim() || out.key;
    out.type = field.type || "text";
    out.required = field.required === true;
    out.unique = field.unique === true;
    out.visible = field.visible !== false;
    out.editable = field.editable !== false;
    out.filterable = field.filterable !== false;
    if (out.default === "" || out.default === undefined || out.default === null) {
      delete out.default;
    } else if (out.type === "number") {
      out.default = Number(out.default);
    } else if (out.type === "boolean") {
      out.default = String(out.default) === "true" || out.default === true || out.default === 1;
    } else if (out.type === "enum") {
      out.default = String(out.default);
    } else {
      out.default = String(out.default);
    }
    for (const key of ["min", "max", "minLength", "maxLength"]) {
      if (out[key] === "" || out[key] === undefined || out[key] === null) delete out[key];
      else out[key] = Number(out[key]);
    }
    if (out.type === "number") out.integer = field.integer === true;
    else delete out.integer;
    if (out.type === "enum") {
      out.options = (field.options ?? []).map((option, optionIndex) => ({
        value: String(option.value ?? "").trim(),
        label: String(option.label ?? "").trim() || String(option.value ?? "").trim(),
        order: optionIndex,
        disabled: option.disabled === true,
      }));
    } else {
      delete out.options;
    }
    if (out.type !== "file") delete out.fileNote;
    else if (typeof out.fileNote !== "string") delete out.fileNote;
    return out;
  });
  return {
    tableId: draft.tableId,
    key: String(draft.key ?? "").trim(),
    name: String(draft.name ?? "").trim(),
    description: String(draft.description ?? ""),
    schemaVersion: draft.isNew ? 1 : draft.schemaVersion ?? 1,
    audit: { enabled: draft.audit !== false },
    softDelete: { enabled: draft.softDelete === true },
    fields,
  };
}

function fieldConfigHtml(field, index) {
  const type = field.type || "text";
  if (type === "enum") {
    const options = (field.options ?? [])
      .map(
        (option, optionIndex) => `<div class="option-row" data-option-row data-field-index="${index}" data-option-index="${optionIndex}">
          <input data-option-prop="value" value="${escapeHtml(option.value ?? "")}" placeholder="value（稳定）" aria-label="选项 value" />
          <input data-option-prop="label" value="${escapeHtml(option.label ?? "")}" placeholder="显示文字" aria-label="选项 label" />
          <button type="button" class="icon-btn danger" data-designer-action="remove-option" data-index="${index}" data-option-index="${optionIndex}" title="移除选项" aria-label="移除选项 ${optionIndex + 1}">${ICONS.close}</button>
        </div>`,
      )
      .join("");
    return `<div class="field-options">
      <div class="field-options-head">
        <span class="field-config-label">枚举选项</span>
        <button type="button" class="icon-btn overview-icon-btn" data-designer-action="add-option" data-index="${index}" title="添加选项" aria-label="添加选项">${ICONS.plus}</button>
      </div>
      <div class="option-list">${options || '<p class="empty-note">至少需要一个选项</p>'}</div>
    </div>`;
  }
  if (type === "number") {
    return `<label class="flag-pill"><input type="checkbox" data-field-prop="integer" ${field.integer ? "checked" : ""} /><span>整数</span></label>
      <label class="inline-field field-num"><span>最小值</span><input type="number" data-field-prop="min" value="${escapeHtml(field.min ?? "")}" /></label>
      <label class="inline-field field-num"><span>最大值</span><input type="number" data-field-prop="max" value="${escapeHtml(field.max ?? "")}" /></label>`;
  }
  if (type === "text" || type === "longText") {
    return `<label class="inline-field field-num"><span>最小长度</span><input type="number" min="0" data-field-prop="minLength" value="${escapeHtml(field.minLength ?? "")}" /></label>
      <label class="inline-field field-num"><span>最大长度</span><input type="number" min="0" data-field-prop="maxLength" value="${escapeHtml(field.maxLength ?? "")}" /></label>`;
  }
  if (type === "file") {
    return `<label class="inline-field field-wide"><span>文件说明</span><input data-field-prop="fileNote" value="${escapeHtml(field.fileNote ?? "")}" placeholder="只保存 URL 或引用，不上传文件字节" /></label>`;
  }
  return "";
}

function renderTableDesigner(file) {
  const draft = state.designer;
  if (!draft) {
    showOverview(file);
    return;
  }
  $("stage-empty").hidden = true;
  $("preview").hidden = true;
  const panel = $("overview");
  panel.classList.remove("overview-clean");
  panel.classList.add("overview-designer");
  panel.hidden = false;
  const plan = state.pendingPlan;
  const fieldsHtml = draft.fields
    .map((field, index) => {
      const type = field.type || "text";
      const keyDisabled = !draft.isNew && field._existing ? "disabled" : "";
      const fieldLabel = escapeHtml(field.name || field.key || `字段 ${index + 1}`);
      const typeOptions = FIELD_TYPES.map(
        ([value, label]) => `<option value="${value}" ${type === value ? "selected" : ""}>${label}</option>`,
      ).join("");
      return `<article class="field-card" data-field-card data-field-index="${index}">
        <div class="field-row">
          <span class="field-index" title="第 ${index + 1} 个字段">${index + 1}</span>
          <label class="inline-field field-name"><span>显示名</span><input data-field-prop="name" value="${escapeHtml(field.name ?? "")}" placeholder="显示名" aria-label="显示名" /></label>
          <label class="inline-field field-key"><span>key</span><input data-field-prop="key" value="${escapeHtml(field.key ?? "")}" ${keyDisabled} placeholder="例如 status" aria-label="key" /></label>
          <label class="inline-field field-type"><span>类型</span><select data-field-prop="type" aria-label="类型">${typeOptions}</select></label>
          <label class="inline-field field-default"><span>默认值</span><input data-field-prop="default" value="${escapeHtml(field.default ?? "")}" placeholder="${type === "boolean" ? "true / false" : "可选"}" aria-label="默认值" /></label>
          ${type === "enum" ? "" : fieldConfigHtml(field, index)}
          <div class="field-flags">
            <label class="flag-pill"><input type="checkbox" data-field-prop="required" ${field.required ? "checked" : ""} /><span>必填</span></label>
            <label class="flag-pill"><input type="checkbox" data-field-prop="unique" ${field.unique ? "checked" : ""} /><span>唯一</span></label>
            <label class="flag-pill" title="列表/表单可见"><input type="checkbox" data-field-prop="visible" ${field.visible !== false ? "checked" : ""} /><span>可见</span></label>
            <label class="flag-pill"><input type="checkbox" data-field-prop="editable" ${field.editable !== false ? "checked" : ""} /><span>可编辑</span></label>
            <label class="flag-pill"><input type="checkbox" data-field-prop="filterable" ${field.filterable !== false ? "checked" : ""} /><span>可筛选</span></label>
          </div>
          <span class="field-actions">
            <button type="button" class="icon-btn" data-designer-action="field-up" data-index="${index}" title="上移" aria-label="上移字段 ${fieldLabel}" ${index === 0 ? "disabled" : ""}>${ICONS.arrowUp}</button>
            <button type="button" class="icon-btn" data-designer-action="field-down" data-index="${index}" title="下移" aria-label="下移字段 ${fieldLabel}" ${index === draft.fields.length - 1 ? "disabled" : ""}>${ICONS.arrowDown}</button>
            <button type="button" class="icon-btn danger" data-designer-action="field-remove" data-index="${index}" title="删除字段" aria-label="删除字段 ${fieldLabel}">${ICONS.trash}</button>
          </span>
        </div>
        ${type === "enum" ? fieldConfigHtml(field, index) : ""}
      </article>`;
    })
    .join("");

  const previewHtml = plan
    ? `<div class="dialog-overlay" data-designer-preview-backdrop>
      <section class="dialog-card dialog-wide designer-preview-dialog" role="dialog" aria-modal="true" aria-labelledby="designer-preview-title" data-table-preview>
        <div class="dialog-head">
          <h2 id="designer-preview-title">保存前预览</h2>
          <button type="button" class="dialog-close" data-overview-action="cancel-preview" aria-label="关闭" title="关闭"><svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M4 4l8 8M12 4l-8 8"/></svg></button>
        </div>
        <div class="dialog-body">
          <p>待执行迁移：${
            (plan.plan.newMigrations ?? []).length === 0
              ? "无结构变更（仅更新元数据）"
              : (plan.plan.newMigrations ?? []).map((m) => `v${m.version} ${escapeHtml(m.name)}`).join("、")
          }</p>
          ${
            (plan.blockers ?? []).length > 0
              ? `<div class="preview-error" role="alert">${plan.blockers
                  .map((message) => `<p>${escapeHtml(message)}</p>`)
                  .join("")}</div>`
              : ""
          }
          ${
            (plan.plan.breaking ?? []).length > 0
              ? `<div class="preview-breaking"><strong>破坏性变更（需要确认）</strong><ul>${plan.plan.breaking
                  .map((item) => `<li>${escapeHtml(item.message ?? item.code)}</li>`)
                  .join("")}</ul></div>`
              : ""
          }
          ${
            (plan.plan.affectedPages ?? []).length > 0
              ? `<p class="preview-refs">受影响的智能组件：${plan.plan.affectedPages
                  .map((ref) => `${escapeHtml(ref.page)}#${escapeHtml(ref.componentId)}`)
                  .join("、")}</p>`
              : ""
          }
          <pre class="sql-preview">${escapeHtml(plan.plan.sql || "（无结构变更，仅更新元数据）")}</pre>
        </div>
        <div class="dialog-actions">
          <button type="button" class="btn" data-overview-action="cancel-preview">返回修改</button>
          <button type="button" class="btn primary" data-overview-action="confirm-save" ${
            (plan.blockers ?? []).length > 0 ? "disabled" : ""
          }>${(plan.plan.breaking ?? []).length > 0 ? "确认破坏性变更并保存" : "确认保存"}</button>
        </div>
      </section>
    </div>`
    : "";

  panel.innerHTML = `<div class="table-designer" data-table-designer>
    <header class="designer-head">
      <div>
        <h2>${draft.isNew ? "新建数据表" : `编辑数据表 · ${escapeHtml(draft.name || draft.key)}`}</h2>
        <p class="empty-note">${draft.isNew ? "保存时生成 schemaVersion 1 与建表迁移。" : `key：${escapeHtml(draft.key)}（保存后不可变）· 当前 schemaVersion v${draft.schemaVersion ?? 1}`}</p>
      </div>
      <span class="section-actions">
        <button type="button" class="icon-btn overview-icon-btn" data-overview-action="back-to-overview" title="返回项目" aria-label="返回项目">${ICONS.back}</button>
        <button type="button" class="icon-btn overview-icon-btn primary" data-overview-action="preview-save" title="保存" aria-label="保存">${ICONS.check}</button>
      </span>
    </header>
    <section class="designer-section">
      <h3>基础</h3>
      <div class="designer-inline">
        <label class="inline-field base-name"><span>显示名</span><input data-table-prop="name" value="${escapeHtml(draft.name ?? "")}" placeholder="例如 订单" /></label>
        <label class="inline-field base-key"><span>key</span><input data-table-prop="key" value="${escapeHtml(draft.key ?? "")}" ${draft.isNew ? "" : "disabled"} placeholder="例如 orders" /></label>
        <label class="inline-field base-desc"><span>说明</span><input data-table-prop="description" value="${escapeHtml(draft.description ?? "")}" placeholder="可选" /></label>
      </div>
    </section>
    <section class="designer-section">
      <div class="section-head">
        <h3>字段 <span class="field-count">${draft.fields.length}</span></h3>
        <button type="button" class="icon-btn overview-icon-btn" data-designer-action="add-field" title="新增字段" aria-label="新增字段">${ICONS.plus}</button>
      </div>
      <div class="field-list">${fieldsHtml || '<p class="empty-note">还没有字段；点右上角 + 开始设计。</p>'}</div>
    </section>
    <section class="designer-section">
      <h3>系统字段</h3>
      <div class="system-row"><code>id</code><span>TEXT PRIMARY KEY（UUIDv7，由 CRUD 组件调用 generate_id 生成）</span></div>
      <label class="check-row"><input type="checkbox" data-table-toggle="audit" ${draft.audit ? "checked" : ""} /> 审计字段 created_at / updated_at（默认开启）</label>
      <label class="check-row"><input type="checkbox" data-table-toggle="soft" ${draft.softDelete ? "checked" : ""} /> 软删除 deleted_at（默认关闭；关闭前需恢复/清理已删行）</label>
    </section>
  </div>${previewHtml}`;
}

async function newTable(fileId) {
  const doc = await loadDoc(fileId).catch(() => null);
  if (doc === null) return;
  expandOnly(fileId);
  state.selected = { kind: "table", fileId, tableId: "" };
  state.designer = draftFromTable(null, true);
  state.pendingPlan = null;
  renderTree();
  await renderStage();
  remember();
  if (treeFold.isMobile()) treeFold.set(true);
}

async function selectTable(fileId, tableId) {
  const doc = await loadDoc(fileId).catch(() => null);
  const table = (doc?.tables ?? []).find((entry) => entry.tableId === tableId);
  if (table === undefined) {
    await selectProject(fileId);
    return;
  }
  expandOnly(fileId);
  state.selected = { kind: "table", fileId, tableId };
  state.designer = draftFromTable(table, false);
  state.pendingPlan = null;
  renderTree();
  await renderStage();
  remember();
  if (treeFold.isMobile()) treeFold.set(true);
}

async function previewTableSave() {
  const file = selectedFile();
  const draft = state.designer;
  if (file === null || draft === null) return;
  setBusy(true);
  try {
    const table = prepareTableDraft(draft);
    const doc = await loadDoc(file.id);
    const oldTables = Array.isArray(doc.tables) ? doc.tables : [];
    const tables = draft.isNew
      ? [...oldTables, table]
      : oldTables.map((entry) => (entry.tableId === table.tableId ? table : entry));
    const plan = await invoke("plan_table_change", { id: file.id, tables });
    const blockers = [];
    for (const oldTable of oldTables) {
      const next = tables.find((entry) => entry.tableId === oldTable.tableId);
      if (next === undefined) continue;
      if (oldTable.softDelete?.enabled === true && next.softDelete?.enabled !== true) {
        const count = await softDeletedCounts(ui, databaseFor(file.id, file.database), oldTable, next);
        if (count > 0) {
          blockers.push(`表「${oldTable.name}」还有 ${count} 条软删记录；请先恢复或清理已删行，再关闭软删除。`);
        }
      }
    }
    state.pendingPlan = { plan, blockers, tableId: table.tableId };
    renderTableDesigner(file);
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

async function confirmTableSave() {
  const file = selectedFile();
  const pending = state.pendingPlan;
  if (file === null || pending === null || pending.blockers.length > 0) return;
  setBusy(true);
  try {
    const { plan, tableId } = pending;
    const current = await invoke("get_file", { id: file.id });
    if (plan.revision !== null && plan.revision !== undefined && current.revision !== plan.revision) {
      throw new Error("数据表已被修改，请重新打开项目后再保存");
    }
    const outcome = await applyDevelopmentMigrations(
      ui,
      databaseFor(file.id, file.database),
      plan.migrations,
      current,
    );
    await invoke("save_tables", {
      id: file.id,
      tables: plan.tables,
      expectedRevision: plan.revision,
      confirmBreaking: (plan.breaking ?? []).length > 0,
    });
    state.docs.delete(file.id);
    state.pendingPlan = null;
    state.designer = null;
    await loadFiles();
    const doc = await loadDoc(file.id);
    const saved = (doc.tables ?? []).find((entry) => entry.tableId === tableId);
    if (saved !== undefined) {
      state.selected = { kind: "table", fileId: file.id, tableId: saved.tableId };
      state.designer = draftFromTable(saved, false);
    } else {
      state.selected = { kind: "project", fileId: file.id };
    }
    await loadFiles();
    renderTree();
    await renderStage();
    remember();
    const cleaned = (outcome.cleanup?.dropObjects ?? []).map((object) => object.name);
    const cleanedVersions = outcome.cleanup?.dropMigrationVersions ?? [];
    const cleanupNote = cleaned.length > 0 || cleanedVersions.length > 0
      ? `（已清理旧开发库对象：${[...cleaned, ...cleanedVersions.map((version) => `迁移 v${version}`)].join("、")}）`
      : "";
    toast(
      `${saved === undefined ? "已保存数据表" : `已保存数据表 ${saved.name}`}${cleanupNote}`,
      "success",
    );
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

async function deleteTable(fileId, tableId) {
  const doc = await loadDoc(fileId).catch(() => null);
  const table = (doc?.tables ?? []).find((entry) => entry.tableId === tableId);
  if (doc === null || table === undefined) return;
  const refs = [];
  for (const page of doc.pages ?? []) {
    for (const component of page.snapshot?.components ?? []) {
      if (component?.component === "CrudBlock" && component.tableId === tableId) {
        refs.push(`${page.name}#${component.id}`);
      }
    }
  }
  const text = refs.length > 0
    ? `数据表「${table.name}」被 ${refs.length} 个智能组件引用（${refs.join("、")}）。删除会删除表与全部数据，并破坏这些引用。确定继续？`
    : `删除数据表「${table.name}」（${table.key}）及其全部数据？此操作不能撤销。`;
  if (!(await confirmDialog({ title: "删除数据表", text, ok: "删除" }))) return;
  setBusy(true);
  try {
    const current = await invoke("get_file", { id: fileId });
    if (!(current.tables ?? []).some((entry) => entry.tableId === tableId)) {
      throw new Error("数据表已被修改，请重新打开项目后再操作");
    }
    const tables = (current.tables ?? []).filter((entry) => entry.tableId !== tableId);
    const plan = await invoke("plan_table_change", { id: fileId, tables });
    await applyDevelopmentMigrations(
      ui,
      databaseFor(fileId, current.database),
      plan.migrations,
      current,
    );
    await invoke("save_tables", {
      id: fileId,
      tables: plan.tables,
      expectedRevision: plan.revision,
      confirmBreaking: true,
    });
    state.docs.delete(fileId);
    state.pendingPlan = null;
    state.designer = null;
    if (state.selected?.fileId === fileId && state.selected?.kind === "table") {
      state.selected = { kind: "project", fileId };
    }
    await refresh();
    toast(`已删除数据表 ${table.name}`, "success");
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

async function setProjectVisibility(file, isPublic) {
  try {
    await invoke("save_project_meta", {
      id: file.id,
      visibility: isPublic ? "public" : "private",
    });
    state.docs.delete(file.id);
    await loadFiles();
    await loadDoc(file.id);
    renderTree();
    await renderStage();
    toast(isPublic ? "已设为公共项目：其他项目可以查看并复制本项目的表" : "已设为私有项目", "success");
  } catch (error) {
    fail(error);
    await renderStage();
  }
}

function openCopyDialog(file) {
  void (async () => {
    let data;
    try {
      data = await invoke("list_public_tables", { exclude: file.id });
    } catch (error) {
      fail(error);
      return;
    }
    const entries = [];
    for (const project of data?.projects ?? []) {
      for (const table of project.tables ?? []) {
        entries.push({
          sourceProjectId: project.projectId,
          projectName: project.projectName,
          table,
        });
      }
    }
    if (entries.length === 0) {
      toast("还没有其他公共项目的数据表可以复制");
      return;
    }
    const dialog = document.createElement("dialog");
    dialog.className = "copy-dialog";
    dialog.setAttribute("aria-labelledby", "copy-title");
    dialog.innerHTML = `<form method="dialog">
      <div class="dialog-head"><h2 id="copy-title">从公共项目复制数据表</h2><button type="button" class="dialog-close" data-dialog-close aria-label="关闭" title="关闭"><svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M4 4l8 8M12 4l-8 8"/></svg></button></div>
      <div class="dialog-body">
        <div class="field">
          <label for="copy-source">选择数据表</label>
          <select id="copy-source">
            ${entries
              .map(
                (entry, index) =>
                  `<option value="${index}">${escapeHtml(entry.projectName)} / ${escapeHtml(entry.table.name)}（${escapeHtml(entry.table.key)}）</option>`,
              )
              .join("")}
          </select>
        </div>
        <div class="field">
          <label for="copy-name">新表名称（可选，冲突时自动加「副本」后缀）</label>
          <input id="copy-name" maxlength="120" placeholder="${escapeHtml(entries[0].table.name)}" />
        </div>
        <label class="check-row"><input type="checkbox" id="copy-data" /> 同时复制数据（默认只复制表结构；保留主键、审计时间与软删状态）</label>
        <p class="hint" id="copy-hint">读取源表行数…</p>
        <p class="hint">复制完成后目标表是普通本地表，可读写，与源表互不影响。</p>
      </div>
      <div class="dialog-actions">
        <button type="button" class="btn" id="copy-cancel">取消</button>
        <button type="submit" class="btn primary">复制到当前项目</button>
      </div>
    </form>`;
    document.body.append(dialog);
    dialog.addEventListener("close", () => dialog.remove());
    const close = () => closeDialog(dialog);
    const sourceSelect = dialog.querySelector("#copy-source");
    const hint = dialog.querySelector("#copy-hint");
    async function refreshHint() {
      const entry = entries[Number(sourceSelect.value)];
      if (!entry) return;
      hint.textContent = `读取「${entry.table.name}」行数…`;
      try {
        const result = await callTurso(ui, "select", {
          table: entry.table.key,
          database: databaseFor(entry.sourceProjectId, entry.database),
          columns: ["id"],
          deleted: "include",
          limit: 1,
          count: "exact",
        });
        const total = typeof result?.page?.total === "number" ? result.page.total : 0;
        hint.textContent = `源表约 ${total} 行；勾选「同时复制数据」会复制全部行（含软删行）`;
      } catch {
        hint.textContent = "无法读取源表行数（可先确认公共项目的数据库可读）";
      }
    }
    sourceSelect.addEventListener("change", () => void refreshHint());
    dialog.querySelector("#copy-cancel").addEventListener("click", close);
    dialog.querySelector("form").addEventListener("submit", (event) => {
      event.preventDefault();
      const entry = entries[Number(sourceSelect.value)];
      const name = dialog.querySelector("#copy-name").value.trim();
      const copyData = dialog.querySelector("#copy-data").checked;
      close();
      if (entry) void copyPublicTable(file, entry, name, copyData);
    });
    openDialog(dialog);
    void refreshHint();
  })();
}

async function copyPublicTable(file, entry, name, copyData) {
  setBusy(true);
  try {
    const args = {
      targetProjectId: file.id,
      sourceProjectId: entry.sourceProjectId,
      tableId: entry.table.tableId,
    };
    if (name !== "") args.name = name;
    const plan = await invoke("plan_copy_table", args);
    const copy = {
      copyData: copyData === true,
      source: plan.source,
      sourceTable: entry.table,
      target: plan.target,
      table: plan.table,
      copiedRows: 0,
    };
    await saveTablePlan({ ui, invoke }, file.id, plan, { copy, database: file.database });
    state.docs.delete(file.id);
    await loadFiles();
    const doc = await loadDoc(file.id);
    const saved = (doc.tables ?? []).find((table) => table.tableId === plan.table.tableId);
    expandOnly(file.id);
    if (saved !== undefined) {
      state.selected = { kind: "table", fileId: file.id, tableId: saved.tableId };
      state.designer = draftFromTable(saved, false);
    } else {
      await selectProject(file.id);
    }
    state.pendingPlan = null;
    renderTree();
    await renderStage();
    remember();
    toast(
      `已复制数据表 ${plan.table.name}${copyData ? `（含 ${copy.copiedRows} 条数据）` : ""}`,
      "success",
    );
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

// ---------- 操作 ----------

async function refresh() {
  await loadFiles();
  if (state.selected !== null && state.selected.kind !== "complex") {
    await loadDoc(state.selected.fileId).catch(() => null);
  }
  renderTree();
  await renderStage();
  remember();
}

async function selectProject(id, { expand = true } = {}) {
  if (expand) expandOnly(id);
  state.selected = { kind: "project", fileId: id };
  state.designer = null;
  state.pendingPlan = null;
  await loadDoc(id).catch(() => null);
  renderTree();
  await renderStage();
  remember();
  if (treeFold.isMobile()) treeFold.set(true);
}

async function selectSimpleGroup(fileId, group) {
  const file = state.files.find((entry) => entry.id === fileId);
  if (file === undefined) return;
  await loadDoc(fileId).catch(() => null);
  expandOnly(fileId);
  state.selected = {
    kind: group === "pages" ? "simple-pages" : "simple-tables",
    fileId,
  };
  state.designer = null;
  state.pendingPlan = null;
  renderTree();
  await renderStage();
  remember();
  if (treeFold.isMobile()) treeFold.set(true);
}

async function selectComplex(id, tab = "requirement", group = undefined, action = undefined, leaf = undefined) {
  expandOnly(id);
  state.selected = {
    kind: "complex",
    fileId: id,
    tab,
    ...(group ? { group } : {}),
    ...(action ? { action } : {}),
    ...(leaf ? { leaf } : {}),
  };
  state.designer = null;
  state.pendingPlan = null;
  await loadComplexResources(id);
  renderTree();
  await renderStage();
  remember();
  if (treeFold.isMobile()) treeFold.set(true);
}

async function selectPage(fileId, page) {
  expandOnly(fileId);
  state.selected = { kind: "page", fileId, page };
  state.designer = null;
  state.pendingPlan = null;
  await loadDoc(fileId).catch(() => null);
  renderTree();
  await renderStage();
  remember();
  // 手机上选中页面后进入主窗口；顶栏左侧的返回按钮可回到项目列表。
  if (treeFold.isMobile()) treeFold.set(true);
}

function openEditor(fileId, page) {
  if (fileId === undefined) return;
  const query = new URLSearchParams({ project: fileId });
  if (typeof page === "string" && page !== "") query.set("page", page);
  // 旧声明式项目已不兼容；标准工程统一走 Svelte 编辑器。
  window.location.href = `editor/svelte.html?${query.toString()}`;
}

async function newProject() {
  let catalog;
  try {
    catalog = await invoke("wb_project_templates", {});
  } catch (error) {
    fail(error);
    return;
  }
  const frontends = Array.isArray(catalog?.frontends) ? catalog.frontends : [];
  const backends = Array.isArray(catalog?.backends) ? catalog.backends : [];
  if (frontends.length === 0 || backends.length === 0) {
    fail(new Error("没有可用的 WebXUI 前端或后端模板"));
    return;
  }
  const defaults = catalog?.defaults || {};
  const defaultFrontend =
    defaults.frontend || frontends.find((template) => template.default)?.id || frontends[0].id;
  const defaultBackend =
    defaults.backend || backends.find((template) => template.default)?.id || backends[0].id;
  const defaultWorkspace =
    typeof catalog?.default_workspace === "string" ? catalog.default_workspace.trim() : "";
  const values = await formDialog({
    title: "新建项目",
    submit: "创建",
    fields: [
      {
        name: "kind",
        label: "项目类型",
        type: "select",
        value: "simple",
        options: [
          { value: "simple", label: "简单项目（页面 + 数据表）" },
          { value: "complex", label: "复杂项目（需求 → 原型 → 开发 → 发布）" },
        ],
      },
      {
        name: "frontend",
        label: "前端模板",
        type: "select",
        value: defaultFrontend,
        options: frontends.map((template) => ({
          value: template.id,
          label: template.label || template.id,
        })),
        showIf: (values) => !(values.kind === "complex" && values.headless === true),
      },
      {
        name: "backend",
        label: "后端模板",
        type: "select",
        value: defaultBackend,
        options: backends.map((template) => ({
          value: template.id,
          label: template.label || template.id,
        })),
      },
      { name: "name", label: "项目名称", value: "", placeholder: "例如 待办清单" },
      {
        name: "headless",
        label: "无页面应用",
        hint: "跳过原型/G2",
        type: "checkbox",
        value: false,
      },
      {
        name: "workspace",
        label: "工作区绝对路径（仅复杂项目需要）",
        value: "",
        placeholder: defaultWorkspace || "D:\\work\\my-app",
        required: false,
        maxlength: 400,
        showIf: (values) => values.kind === "complex",
      },
      {
        name: "public",
        label: "公共项目（可查看/复制表）",
        type: "checkbox",
        value: false,
        showIf: (values) => values.kind === "simple",
      },
    ],
  });
  if (values === null || values.name === "") return;
  setBusy(true);
  try {
    if (values.kind === "complex") {
      const workspace = (values.workspace || "").trim();
      const request = {
        title: values.name,
        kind: "complex",
        frontend: values.frontend,
        backend: values.backend,
        headless: values.headless === true,
      };
      if (workspace !== "") request.workspace = workspace;
      const created = await invoke("wb_project_create", request);
      await loadFiles();
      await selectComplex(created.project.id, "requirement");
      return;
    }
    const created = await invoke("wb_project_create", {
      title: values.name,
      kind: "simple",
      frontend: values.frontend,
      backend: values.backend,
    });
    await loadFiles();
    await selectProject(created.project.id);
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

/** 页面改名时同步该文件所有页面里的 Embed 引用。 */
function renamePageEmbeds(snapshot, from, to) {
  const components = snapshot?.components;
  if (!Array.isArray(components)) return snapshot;
  const encodedFrom = encodeURIComponent(from);
  const encodedTo = encodeURIComponent(to);
  let changed = false;
  const next = components.map((component) => {
    if (component?.component !== "Embed" || typeof component.src !== "string") return component;
    const src = component.src;
    let replacement = src;
    if (src === from) replacement = to;
    else {
      for (const form of [encodedFrom, from]) {
        if (src === `/p/${form}`) {
          replacement = `/p/${encodedTo}`;
          break;
        }
        const pathOnly = src.split("?")[0] ?? "";
        if (pathOnly.endsWith(`/p/${form}`)) {
          replacement = src.replace(`/p/${form}`, `/p/${encodedTo}`);
          break;
        }
      }
    }
    if (replacement === src) return component;
    changed = true;
    return { ...component, src: replacement };
  });
  return changed ? { ...snapshot, components: next } : snapshot;
}

async function renamePage(file, pageName) {
  const doc = await loadDoc(file.id).catch(() => null);
  if (doc === null) return;
  const target = doc.pages.find((page) => page.name === pageName);
  if (target === undefined) return;
  const values = await formDialog({
    title: `重命名页面「${target.title ?? target.name}」`,
    submit: "保存",
    fields: [
      { name: "name", label: "页面名（小写 slug）", value: target.name },
      { name: "title", label: "标题", value: target.title ?? target.name },
    ],
  });
  if (values === null) return;
  const name = values.name.trim();
  const title = values.title.trim() || name;
  if (name === target.name && title === (target.title ?? target.name)) return;
  if (!/^[a-z0-9][a-z0-9_-]{0,63}$/.test(name)) {
    toast("页面名只能包含小写字母、数字、- 和 _，并以字母或数字开头");
    return;
  }
  if (name !== target.name && doc.pages.some((page) => page.name === name)) {
    toast(`页面名 ${name} 已存在`);
    return;
  }
  setBusy(true);
  try {
    if (file.svelte === true) {
      await invoke("svelte_page_rename", {
        project_id: file.id,
        name: target.name,
        next_name: name,
        title,
      });
      state.docs.delete(file.id);
      await refresh();
      toast(`已重命名页面 ${name}`, "success");
      remember();
      return;
    }
    const pages = doc.pages.map((page) => {
      const snapshot =
        name !== target.name ? renamePageEmbeds(page.snapshot, target.name, name) : page.snapshot;
      if (page.name !== target.name) return { ...page, snapshot };
      // surfaceId 是 snapshot 的身份，和页面名必须一致；不同步的话编辑器下次
      // 打开会以「页面与 snapshot 的 surfaceId 不一致」把整页丢掉（画布空白）。
      return { ...page, name, title, snapshot: { ...snapshot, surfaceId: name } };
    });
    await invoke("save_file", {
      id: file.id,
      name: file.name,
      pages,
      expectedRevision: file.revision,
    });
    state.docs.delete(file.id);
    await refresh();
    toast(`已重命名页面 ${name}`, "success");
    remember();
  } catch (error) {
    toast(`重命名页面失败：${error instanceof Error ? error.message : String(error)}`);
  } finally {
    setBusy(false);
  }
}

async function exportProject(file) {
  if (file.svelte === true) {
    // 标准 Svelte 项目下载源码 ZIP；走 $blob 传输，避免旧 .wxui JSON 超过
    // 宿主 1 MiB 帧上限导致 30 秒超时和 service is not available。
    try {
      const result = await ui.invokeResult("export_source_zip", { id: file.id }, { timeoutMs: 180000 });
      if (result.isError) throw new Error(result.text || "下载源码失败");
      const blobId = result.structuredContent?.["$blob"];
      if (typeof blobId !== "string") throw new Error("下载源码没有返回 blob");
      const link = Array.isArray(result.content)
        ? result.content.find(
            (part) =>
              part &&
              typeof part === "object" &&
              part.type === "resource_link" &&
              typeof part.name === "string",
          )
        : undefined;
      const filename =
        link && typeof link.name === "string" ? link.name : `${file.name}-source.zip`;
      await ui.downloadBlob(blobId, { filename });
      toast(`已下载源码 ${filename}`, "success");
    } catch (error) {
      fail(error);
    }
    return;
  }
  const doc = await loadDoc(file.id).catch(() => null);
  if (doc === null) return;
  const body = {
    format: "webxui-file/1",
    id: file.id,
    name: file.name,
    revision: file.revision,
    updatedAt: file.updatedAt,
    pages: doc.pages,
  };
  if (doc.tokens !== undefined) body.tokens = doc.tokens;
  if (doc.app !== undefined) body.app = doc.app;
  if (doc.visibility !== undefined) body.visibility = doc.visibility;
  if (doc.tables !== undefined) body.tables = doc.tables;
  if (doc.migrations !== undefined) body.migrations = doc.migrations;
  const blob = new Blob([`${JSON.stringify(body, null, 2)}\n`], {
    type: "application/json",
  });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `${file.name}.wxui`;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
  toast(`已导出 ${file.name}.wxui`, "success");
}

async function editProjectInfo(file) {
  const values = await formDialog({
    title: "修改项目信息",
    submit: "保存",
    fields: [
      {
        name: "id",
        label: "项目 ID",
        value: file.id,
        placeholder: "小写字母/数字/_-，例如 my-app",
        maxlength: 64,
      },
      { name: "name", label: "项目名称", value: file.name, placeholder: "例如 待办清单" },
      {
        name: "public",
        label: "公共项目（可查看/复制表）",
        type: "checkbox",
        value: file.visibility === "public",
      },
    ],
  });
  if (values === null) return;
  const nextId = values.id === "" ? file.id : values.id;
  const nextName = values.name === "" ? file.name : values.name;
  const nextVisibility = values.public === true ? "public" : "private";
  const visibility = file.visibility === "public" ? "public" : "private";
  if (nextId === file.id && nextName === file.name && nextVisibility === visibility) return;
  setBusy(true);
  try {
    const args = { id: file.id, name: nextName, visibility: nextVisibility };
    if (file.svelte === true) {
      const saved = await invoke("save_project_meta", args);
      if (nextName !== file.name) {
        await invoke("wb_project_rename", { project_id: file.id, title: nextName });
      }
      state.docs.delete(file.id);
      await loadFiles();
      await loadDoc(file.id);
      renderTree();
      renderCrumbs();
      await renderStage();
      closeDialog($("form-dialog"));
      return;
    }
    if (nextId !== file.id) args.newId = nextId;
    const saved = await invoke("save_project_meta", args);
    state.docs.delete(file.id);
    state.docs.delete(saved.id);
    if (state.selected !== null && state.selected.fileId === file.id) {
      state.selected = { ...state.selected, fileId: saved.id };
    }
    if (state.expanded.has(file.id)) expandOnly(saved.id);
    await loadFiles();
    await loadDoc(saved.id);
    renderTree();
    await renderStage();
    remember();
    toast("已保存项目信息", "success");
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

async function deleteProject(file) {
  if (file.synthetic === true) {
    toast("默认项目是旧 pages 的兼容视图，不能删除；可以新建/导入项目替代它");
    return;
  }
  const ok = await confirmDialog({
    title: "删除项目",
    text: file.svelte === true
      ? `删除项目登记「${file.name}」？工作区文件、页面、版本、deck 历史与 Agent/flow 会话都会保留，不会级联删除。`
      : `删除「${file.name}」及其全部页面和版本？这个操作不能撤销。`,
  });
  if (!ok) return;
  setBusy(true);
  try {
    if (file.svelte === true) {
      await invoke("wb_project_delete", { project_id: file.id });
    } else {
      await invoke("delete_file", { id: file.id });
    }
    state.docs.delete(file.id);
    state.expanded.delete(file.id);
    if (state.selected?.fileId === file.id) state.selected = null;
    await refresh();
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

async function newPage(fileId) {
  const file = state.files.find((entry) => entry.id === fileId);
  if (file === undefined) return;
  const doc = await loadDoc(fileId).catch(() => null);
  if (doc === undefined || doc === null) return;
  const values = await formDialog({
    title: `在「${file.name}」里新建页面`,
    submit: "创建",
    fields: [
      {
        name: "name",
        label: "页面名（小写 slug）",
        value: "",
        placeholder: "例如 about",
        maxlength: 64,
      },
      { name: "title", label: "页面标题", value: "", placeholder: "例如 关于我们" },
    ],
  });
  if (values === null || values.name === "" || values.title === "") return;
  if (!/^[a-z0-9][a-z0-9_-]{0,63}$/.test(values.name)) {
    toast("页面名只能用小写字母、数字、- 和 _，且以字母或数字开头");
    return;
  }
  if (doc.pages.some((page) => page.name === values.name)) {
    toast(`页面 ${values.name} 已存在`);
    return;
  }
  setBusy(true);
  try {
    await invoke("save_file", {
      id: fileId,
      name: file.name,
      pages: [
        ...doc.pages,
        // 新页面保持真正的空白；编辑器打开时会补可编辑根，用户编辑后才落盘。
        { name: values.name, title: values.title, snapshot: { surfaceId: values.name, components: [], dataModel: { title: values.title } } },
      ],
      expectedRevision: file.revision,
    });
    state.docs.delete(fileId);
    await refresh();
    // 新建页面后直接进编辑器：用户刚输入的文件应当立即成为当前编辑目标。
    openEditor(fileId, values.name);
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

async function deletePage(fileId, pageName) {
  const file = state.files.find((entry) => entry.id === fileId);
  const doc = await loadDoc(fileId);
  if (file === undefined || doc === undefined) return;
  const page = doc.pages.find((entry) => entry.name === pageName);
  const ok = await confirmDialog({
    title: "删除页面",
    text: `删除页面「${page?.title ?? pageName}」？`,
  });
  if (!ok) return;
  setBusy(true);
  try {
    await invoke("save_file", {
      id: fileId,
      name: file.name,
      pages: doc.pages.filter((entry) => entry.name !== pageName),
      expectedRevision: file.revision,
    });
    state.docs.delete(fileId);
    if (state.selected?.kind === "page" && state.selected.page === pageName) {
      state.selected = { kind: "project", fileId };
    }
    await refresh();
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

function openProjectFile() {
  $("file-input").click();
}

async function importProject(event) {
  const input = event.currentTarget;
  const file = input.files?.[0] ?? null;
  input.value = "";
  if (file === null) return;
  setBusy(true);
  try {
    let payload = JSON.parse(await file.text());
    if (payload?.format === "webxui-svelte-project/1") {
      const imported = await invoke("import_file", { document: payload });
      await loadFiles();
      if (importedProjectSelection(imported.id, state.complexes) === "complex") {
        await selectComplex(imported.id);
      } else {
        await selectProject(imported.id);
      }
      return;
    }
    if (payload === null || typeof payload !== "object" || !Array.isArray(payload.pages)) {
      throw new Error("不是 WebXUI 项目文件（缺 pages）");
    }
    if (payload.format !== undefined && payload.format !== FILE_FORMAT) {
      throw new Error(`不支持的格式 ${payload.format}`);
    }

    const name = typeof payload.name === "string" && payload.name.trim() !== "" ? payload.name : "导入项目";
    const target = typeof payload.id === "string" && /^[a-z0-9][a-z0-9_-]{0,63}$/.test(payload.id)
      ? payload.id
      : slug(name);
    const existing = state.files.find((entry) => entry.id === target || entry.name === name);
    if (existing !== undefined) {
      const choice = await importDialog(existing.name);
      if (choice === null) return;
      if (choice === "overwrite") {
        const doc = await loadDoc(existing.id);
        await invoke("save_file", {
          id: existing.id,
          name,
          pages: payload.pages,
          expectedRevision: doc.revision,
        });
        state.docs.delete(existing.id);
        await loadFiles();
        await selectProject(existing.id);
        toast(`已覆盖 ${existing.name}`, "success");
        return;
      }
      // 「导入副本」继续走 import_file：服务端会给新 id 加后缀。
      payload = { ...payload, name: `${name} 副本` };
    }

    const imported = await invoke("import_file", { document: payload });
    await loadFiles();
    await selectProject(imported.id);
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

async function exportComplexProject(project) {
  try {
    const result = await invoke("wb_project_export", { project_id: project.id });
    const blob = new Blob([`${JSON.stringify(result.content, null, 2)}\n`], {
      type: "application/json",
    });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = result.filename || `${project.title || project.id}.wxui`;
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    toast(`已导出 ${link.download}`, "success");
  } catch (error) {
    fail(error);
  }
}

async function renameComplexProject(project) {
  const values = await formDialog({
    title: "重命名项目",
    submit: "保存",
    fields: [
      { name: "title", label: "项目名称", value: project.title || "", placeholder: "项目名称" },
    ],
  });
  if (values === null || values.title.trim() === "") return;
  const nextTitle = values.title.trim();
  if (nextTitle === project.title) return;
  setBusy(true);
  try {
    await invoke("wb_project_rename", {
      project_id: project.id,
      title: nextTitle,
    });
    await refresh();
    toast("项目已重命名", "success");
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

async function deleteComplexProject(project) {
  const ok = await confirmDialog({
    title: "删除项目",
    text: `删除项目登记「${project.title || project.id}」？将取消并删除该项目关联的 flow run（含运行中的），同时移除 Agent 中对应的项目登记和会话；工作区文件与 .scratch 保留。`,
  });
  if (!ok) return;
  setBusy(true);
  try {
    const scope = await invoke("wb_flow_request_scope", { project_id: project.id });
    const runIds = Array.isArray(scope?.run_ids) ? scope.run_ids : [];
    const runCleanup = await deleteProjectFlowRuns({
      runIds,
      hostRequest: (path, init) => ui.hostRequest(path, init),
    });
    if (runCleanup.failed.length > 0) {
      throw new Error(
        `Flow 运行清理失败：${runCleanup.failed
          .map((item) => `${item.runId}（${item.error}）`)
          .join("；")}`,
      );
    }
    const deleted = await deleteProjectWithAgentRetry({
      invokeDelete: () => invoke("wb_project_delete", { project_id: project.id }),
    });
    if (state.selected?.fileId === project.id) state.selected = null;
    state.expanded.delete(project.id);
    state.resources.delete(project.id);
    await refresh();
    const cleanup = deleted?.agent_cleanup;
    const errors = Array.isArray(cleanup?.errors) ? cleanup.errors : [];
    const removed = Array.isArray(cleanup?.removed) ? cleanup.removed : [];
    const deletedSessions = Array.isArray(cleanup?.sessions_deleted)
      ? cleanup.sessions_deleted
      : [];
    const runText =
      runCleanup.deleted.length > 0 ? `、已删除 ${runCleanup.deleted.length} 条 flow run` : "";
    if (errors.length > 0) {
      toast(`已删除项目登记，但 Agent 清理失败：${errors[0]}`);
    } else if (removed.length > 0 || deletedSessions.length > 0) {
      toast(`已删除项目登记${runText}，并移除 Agent 中对应的项目登记与会话（工作区文件与 .scratch 保留）`, "success");
    } else {
      toast(`已删除项目登记${runText}（未发现对应的 Agent 项目登记或会话；工作区文件与 .scratch 保留）`, "success");
    }
  } catch (error) {
    fail(error);
  } finally {
    setBusy(false);
  }
}

// ---------- 事件 ----------

$("tree").addEventListener("click", async (event) => {
  const action = event.target.closest("[data-action]");
  const row = event.target.closest(".row");
  if (row === null || state.busy) return;
  const fileId = row.dataset.id;
  if (row.dataset.kind === "complex") {
    if (action !== null) {
      event.stopPropagation();
      const name = action.dataset.action;
      const project = state.complexes.find((entry) => entry.id === fileId);
      if (project === undefined) return;
      if (name === "toggle-complex") {
        if (state.expanded.has(fileId)) state.expanded.delete(fileId);
        else {
          expandOnly(fileId);
          await loadComplexResources(fileId);
        }
        renderTree();
        remember();
      } else if (name === "publish") {
        await selectComplex(fileId, "release", undefined, "publish");
      } else if (name === "export") {
        await exportComplexProject(project);
      } else if (name === "rename") {
        await renameComplexProject(project);
      } else if (name === "delete") {
        await deleteComplexProject(project);
      }
      return;
    }
    const currentTab =
      state.selected?.kind === "complex" && state.selected.fileId === fileId
        ? state.selected.tab
        : "requirement";
    await selectComplex(fileId, currentTab);
    return;
  }
  if (row.dataset.kind === "complex-child") {
    if (action !== null) return;
    await selectComplex(
      fileId,
      row.dataset.tab || "requirement",
      row.dataset.group,
      undefined,
      row.dataset.leaf,
    );
    return;
  }
  if (row.dataset.kind === "simple-group") {
    if (action !== null) return;
    await selectSimpleGroup(fileId, row.dataset.group);
    return;
  }
  if (action !== null) {
    event.stopPropagation();
    const name = action.dataset.action;
    const file = state.files.find((entry) => entry.id === fileId);
    if (file === undefined) return;
    if (name === "toggle") {
      if (state.expanded.has(fileId)) state.expanded.delete(fileId);
      else expandOnly(fileId);
      await loadDoc(fileId).catch(() => null);
      renderTree();
      remember();
      return;
    }
    if (name === "new-page") return void newPage(fileId);
    if (name === "new-table") return void newTable(fileId);
    if (name === "edit-table") return void selectTable(fileId, row.dataset.table);
    if (name === "delete-table") return void deleteTable(fileId, row.dataset.table);
    if (name === "publish") return void openPublishDialog(file);
    if (name === "export") return void exportProject(file);
    if (name === "rename") return void editProjectInfo(file);
    if (name === "rename-page") return void renamePage(file, row.dataset.page);
    if (name === "delete") return void deleteProject(file);
    if (name === "edit") return openEditor(fileId, row.dataset.page);
    if (name === "delete-page") return void deletePage(fileId, row.dataset.page);
    return;
  }
  if (row.dataset.kind === "page") await selectPage(fileId, row.dataset.page);
  else if (row.dataset.kind === "table") await selectTable(fileId, row.dataset.table);
  else await selectProject(fileId);
});

$("tree").addEventListener("dblclick", (event) => {
  const row = event.target.closest(".row");
  if (
    row !== null &&
    row.dataset.kind !== "page" &&
    row.dataset.kind !== "table" &&
    row.dataset.kind !== "complex" &&
    row.dataset.kind !== "complex-child" &&
    row.dataset.kind !== "simple-group"
  ) {
    openEditor(row.dataset.id, row.dataset.page);
  }
});

// ---------- 主窗口事件（总览 / 数据表设计器） ----------

$("overview").addEventListener("click", (event) => {
  if (event.target instanceof HTMLElement && event.target.matches("[data-designer-preview-backdrop]")) {
    const current = selectedFile();
    if (current !== null) {
      state.pendingPlan = null;
      renderTableDesigner(current);
    }
    return;
  }
  const target = event.target.closest("[data-overview-action], [data-designer-action]");
  if (target === null || state.busy) return;
  const file = selectedFile();
  if (file === null) return;
  const overviewAction = target.dataset.overviewAction;
  if (overviewAction !== undefined) {
    if (overviewAction === "new-table") void newTable(file.id);
    else if (overviewAction === "copy-public-table") openCopyDialog(file);
    else if (overviewAction === "edit-table") void selectTable(file.id, target.dataset.tableId);
    else if (overviewAction === "delete-table") void deleteTable(file.id, target.dataset.tableId);
    else if (overviewAction === "new-page") void newPage(file.id);
    else if (overviewAction === "delete-page") void deletePage(file.id, target.dataset.page);
    else if (overviewAction === "open-page") void selectPage(file.id, target.dataset.page);
    else if (overviewAction === "edit-page") openEditor(file.id, target.dataset.page);
    else if (overviewAction === "rename-page") void renamePage(file, target.dataset.page);
    else if (overviewAction === "edit-project") void editProjectInfo(file);
    else if (overviewAction === "download-source") void exportProject(file);
    else if (overviewAction === "back-to-overview") void selectProject(file.id);
    else if (overviewAction === "preview-save") void previewTableSave();
    else if (overviewAction === "cancel-preview") {
      state.pendingPlan = null;
      renderTableDesigner(file);
    } else if (overviewAction === "confirm-save") void confirmTableSave();
    return;
  }
  const action = target.dataset.designerAction;
  const draft = state.designer;
  if (action === undefined || draft === null) return;
  const index = Number(target.dataset.index);
  const optionIndex = Number(target.dataset.optionIndex);
  if (action === "add-field") draft.fields.push(blankField());
  else if (action === "field-up" && index > 0) {
    [draft.fields[index - 1], draft.fields[index]] = [draft.fields[index], draft.fields[index - 1]];
  } else if (action === "field-down" && index < draft.fields.length - 1) {
    [draft.fields[index + 1], draft.fields[index]] = [draft.fields[index], draft.fields[index + 1]];
  } else if (action === "field-remove") draft.fields.splice(index, 1);
  else if (action === "add-option") {
    const field = draft.fields[index];
    if (field !== undefined) {
      field.options = field.options ?? [];
      const next = field.options.length + 1;
      field.options.push({ value: `option${next}`, label: `选项${next}`, order: field.options.length, disabled: false });
    }
  } else if (action === "remove-option") {
    draft.fields[index]?.options?.splice(optionIndex, 1);
  }
  state.pendingPlan = null;
  renderTableDesigner(file);
});

function draftFromEvent(event) {
  const target = event.target;
  if (!(target instanceof HTMLElement)) return;
  const toggle = target.matches("select, input[type='checkbox'], input[type='radio']");
  if (toggle) {
    if (event.type !== "change") return;
  } else if (event.type !== "input") return;
  const draft = state.designer;
  const file = selectedFile();
  if (file === null) return;
  if (target.matches("[data-project-public]")) {
    void setProjectVisibility(file, target.checked);
    return;
  }
  if (draft === null) return;
  let changed = false;
  const tableProp = target.dataset.tableProp;
  if (tableProp !== undefined) {
    if (tableProp === "key" && !draft.isNew) return;
    draft[tableProp] = target.value;
    changed = true;
  } else if (target.dataset.tableToggle !== undefined) {
    if (target.dataset.tableToggle === "audit") draft.audit = target.checked;
    else if (target.dataset.tableToggle === "soft") draft.softDelete = target.checked;
    changed = true;
  } else if (target.dataset.fieldProp !== undefined) {
    const card = target.closest("[data-field-index]");
    const index = Number(card?.dataset.fieldIndex);
    const field = draft.fields[index];
    if (field === undefined) return;
    const prop = target.dataset.fieldProp;
    if (prop === "type") {
      field.type = target.value;
      if (field.type === "enum" && (!Array.isArray(field.options) || field.options.length === 0)) {
        field.options = [{ value: "option1", label: "选项1", order: 0, disabled: false }];
      }
      if (field.type !== "number") field.integer = false;
      if (field.type === "file" && field.filterable === true) field.filterable = false;
    } else if (target instanceof HTMLInputElement && target.type === "checkbox") {
      field[prop] = target.checked;
    } else {
      field[prop] = target.value;
    }
    changed = true;
  } else if (target.dataset.optionProp !== undefined) {
    const row = target.closest("[data-option-row]");
    const index = Number(row?.dataset.fieldIndex);
    const optionIndex = Number(row?.dataset.optionIndex);
    const option = draft.fields[index]?.options?.[optionIndex];
    if (option === undefined) return;
    option[target.dataset.optionProp] = target.value;
    changed = true;
  }
  if (changed) {
    state.pendingPlan = null;
    const preview = document.querySelector("[data-table-preview]");
    if (preview !== null) preview.remove();
    if (target.dataset.fieldProp === "type") renderTableDesigner(file);
  }
}

$("overview").addEventListener("input", draftFromEvent);
$("overview").addEventListener("change", draftFromEvent);

$("tree").addEventListener("keydown", (event) => {
  const row = event.target.closest(".row");
  if (row === null) return;
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    row.click();
  }
});

$("stage-edit").addEventListener("click", () => {
  const file = selectedFile();
  const page = selectedPage();
  if (file !== null && page !== null) openEditor(file.id, page.name);
});
$("flow-todo")?.addEventListener("click", () => {
  const url = new URL("workbench.html?todo=1", location.href);
  const complex = selectedComplex();
  if (complex?.workspace) url.searchParams.set("workspace", complex.workspace);
  window.open(url.toString(), "_blank", "noopener");
});
$("new-project").addEventListener("click", () => void newProject());
$("open-project").addEventListener("click", openProjectFile);
$("file-input").addEventListener("change", (event) => void importProject(event));
// ---------- 启动 ----------

async function boot() {
  if (ui === null) {
    toast("需要在 svcd 控制台里打开");
    $("tree-empty").textContent = "这个页面需要通过 svcd 的插件入口打开。";
    return;
  }
  restore();
  try {
    await loadFiles();
    const requestedWorkspace = new URLSearchParams(location.search).get("workspace");
    if (requestedWorkspace) {
      const target = matchWorkspaceProject(state.complexes, requestedWorkspace);
      if (target) {
        await selectComplex(target.id);
        return;
      }
    }
    const selectedComplex =
      state.selected?.kind === "complex" &&
      state.complexes.some((project) => project.id === state.selected.fileId);
    if (selectedComplex) {
      expandOnly(state.selected.fileId);
    } else if (state.selected !== null && state.files.some((file) => file.id === state.selected.fileId)) {
      expandOnly(state.selected.fileId);
      const doc = await loadDoc(state.selected.fileId).catch(() => null);
      if (state.selected.kind === "simple-pages" || state.selected.kind === "simple-tables") {
        // 保留页面/数据表分组视图，文档已加载。
      } else if (state.selected.kind === "table") {
        const table = (doc?.tables ?? []).find((entry) => entry.tableId === state.selected.tableId);
        if (table !== undefined) state.designer = draftFromTable(table, false);
        else state.selected = { kind: "project", fileId: state.selected.fileId };
      }
    } else if (state.files[0] !== undefined) {
      state.selected = { kind: "project", fileId: state.files[0].id };
      expandOnly(state.selected.fileId);
      await loadDoc(state.selected.fileId).catch(() => null);
    } else if (state.complexes[0] !== undefined) {
      state.selected = { kind: "complex", fileId: state.complexes[0].id, tab: "requirement" };
      expandOnly(state.selected.fileId);
    } else {
      state.selected = null;
    }
    // 简单项目页面现在由浏览器编辑器承载；启动时若恢复出上次页面选择，
    // 直接进入编辑器会在打开插件/从编辑器返回时形成“又跳回 test 页”的循环。
    // 启动和返回工作台一律落在项目总览；显式点击页面/编辑入口仍按原逻辑进编辑器。
    if (state.selected?.kind === "page") {
      const restoredPageFile = selectedFile();
      if (restoredPageFile?.svelte === true) {
        state.selected = { kind: "project", fileId: state.selected.fileId };
      }
    }
    const params = new URLSearchParams(location.search);
    const requestedFile = params.get("file");
    const requestedTable = params.get("table");
    if (requestedFile !== null && state.files.some((file) => file.id === requestedFile)) {
      if (params.get("newTable") === "1") {
        await newTable(requestedFile);
        return;
      }
      expandOnly(requestedFile);
      const doc = await loadDoc(requestedFile).catch(() => null);
      if (requestedTable !== null && (doc?.tables ?? []).some((table) => table.tableId === requestedTable)) {
        state.selected = { kind: "table", fileId: requestedFile, tableId: requestedTable };
        const table = doc.tables.find((entry) => entry.tableId === requestedTable);
        state.designer = draftFromTable(table, false);
      } else {
        state.selected = { kind: "project", fileId: requestedFile };
        state.designer = null;
      }
      renderTree();
      await renderStage();
      if (treeFold.isMobile()) treeFold.set(true);
      remember();
      return;
    }
    renderTree();
    await renderStage();
    // 手机端普通打开先显示项目列表；上次的选择保留给主窗口内容。
    if (treeFold.isMobile()) treeFold.set(false);
  } catch (error) {
    fail(error);
  }
}

void boot();
