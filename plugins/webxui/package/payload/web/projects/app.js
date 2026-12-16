/**
 * WebxUI 项目工作台。
 *
 * 顶栏 + 左侧项目树 + 右侧主窗口：单栏选择、主窗口预览、双击/「编辑」进画布。
 * 所有数据都走插件能力（list_files / get_file / create_file / save_file /
 * import_file / delete_file / render），页面本身不缓存任何服务端状态的副本。
 */
import { pluginUI } from "../plugin-ui.mjs";

const ui = pluginUI();
const $ = (id) => document.getElementById(id);

const STORE_KEY = "webxui.workbench.state";
const FILE_FORMAT = "webxui-file/1";

/** @type {{files: any[], docs: Map<string, any>, selected: {kind:'project'|'page', fileId:string, page?:string}|null, expanded: Set<string>, busy: boolean}} */
let stageSeq = 0;
const state = {
  files: [],
  docs: new Map(),
  selected: null,
  expanded: new Set(),
  busy: false,
};

const ICONS = {
  folder:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h3l1.4 1.6h4.6A1.5 1.5 0 0 1 14 6.1v5.4A1.5 1.5 0 0 1 12.5 13h-9A1.5 1.5 0 0 1 2 11.5z" fill="none" stroke="currentColor" stroke-width="1.4"/></svg>',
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

function toast(text) {
  const host = $("toasts");
  if (host === null) return;
  const node = document.createElement("p");
  node.className = "toast";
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

function remember() {
  if (state.selected === null) {
    localStorage.removeItem(STORE_KEY);
    return;
  }
  const { kind, fileId, page } = state.selected;
  localStorage.setItem(
    STORE_KEY,
    JSON.stringify({ kind, fileId, page: page ?? null, expanded: [...state.expanded] }),
  );
}

function restore() {
  try {
    const raw = localStorage.getItem(STORE_KEY);
    if (raw === null) return;
    const saved = JSON.parse(raw);
    if (Array.isArray(saved.expanded)) state.expanded = new Set(saved.expanded);
    if (typeof saved.fileId === "string") {
      state.selected = {
        kind: saved.kind === "page" ? "page" : "project",
        fileId: saved.fileId,
        ...(typeof saved.page === "string" ? { page: saved.page } : {}),
      };
    }
  } catch {
    // 记住上次选择是锦上添花；坏了就从头开始。
  }
}

// ---------- 能力调用 ----------

async function invoke(name, args) {
  return JSON.parse(await ui.invoke(name, args));
}

async function loadFiles() {
  const { files } = await invoke("list_files");
  state.files = files;
  for (const file of state.files) {
    if (!state.docs.has(file.id)) continue;
    if (state.docs.get(file.id).revision !== file.revision) state.docs.delete(file.id);
  }
  if (state.selected !== null && !state.files.some((file) => file.id === state.selected.fileId)) {
    state.selected = null;
  }
}

async function loadDoc(id) {
  if (state.docs.has(id)) return state.docs.get(id);
  const doc = await invoke("get_file", { id });
  state.docs.set(id, doc);
  return doc;
}

function selectedFile() {
  if (state.selected === null) return null;
  return state.files.find((file) => file.id === state.selected.fileId) ?? null;
}

function selectedPage() {
  if (state.selected?.kind !== "page") return null;
  const doc = state.docs.get(state.selected.fileId);
  return doc?.pages.find((page) => page.name === state.selected.page) ?? null;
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
      <span class="row-title" title="${escapeHtml(file.name)}">${escapeHtml(file.name)}</span>
      <span class="row-meta">${file.pages} 页</span>
      <span class="row-actions">
        <button class="icon-btn" type="button" data-action="new-page" title="新建页面" aria-label="在 ${escapeHtml(
          file.name,
        )} 里新建页面">${ICONS.plus}</button>
        <button class="icon-btn" type="button" data-action="publish" title="发布应用工程" aria-label="发布 ${escapeHtml(
          file.name,
        )}">${ICONS.publish}</button>
        <button class="icon-btn" type="button" data-action="export" title="导出 .wxui" aria-label="导出 ${escapeHtml(
          file.name,
        )}">${ICONS.download}</button>
        <button class="icon-btn" type="button" data-action="rename" title="重命名项目" aria-label="重命名 ${escapeHtml(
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

function renderTree() {
  const tree = $("tree");
  tree.innerHTML = state.files
    .map((file) => {
      const expanded = state.expanded.has(file.id);
      const doc = state.docs.get(file.id);
      const pages = expanded && doc !== undefined ? doc.pages.map((page) => pageRow(file, page)).join("") : "";
      return `<li class="tree-group" role="none">${projectRow(file)}${
        pages === "" ? "" : `<ul class="children" role="group">${pages}</ul>`
      }</li>`;
    })
    .join("");
  $("tree-empty").hidden = state.files.length > 0;
}

// ---------- 主窗口 ----------

function renderCrumbs() {
  const file = selectedFile();
  const page = selectedPage();
  if (file === null) {
    $("crumbs").innerHTML = "<span>未选择项目</span>";
    return;
  }
  const trail = [escapeHtml(file.name)];
  if (page !== null) trail.push(`<strong>${escapeHtml(page.title ?? page.name)}</strong>`);
  $("crumbs").innerHTML = trail.join('<span aria-hidden="true">/</span>');
}

function showEmpty() {
  $("overview").hidden = true;
  $("preview").hidden = true;
  $("stage-empty").hidden = false;
}

function showOverview(file) {
  $("stage-empty").hidden = true;
  $("preview").hidden = true;
  const panel = $("overview");
  panel.hidden = false;
  panel.innerHTML = `
    <h2>${escapeHtml(file.name)}</h2>
    <p>项目 <code>${escapeHtml(file.id)}</code>${
      file.pages === 0 ? " · 还没有页面，展开项目后点行尾的 + 新建" : ""
    }</p>
    <dl>
      <div><dt>页面</dt><dd>${file.pages}</dd></div>
      <div><dt>版本</dt><dd>${file.versions ?? 0}</dd></div>
      <div><dt>revision</dt><dd>r${file.revision}</dd></div>
      <div><dt>更新时间</dt><dd>${fmtTime(file.updatedAt)}</dd></div>
    </dl>
  `;
}

function showBlank(page, seq) {
  if (seq !== undefined && seq !== stageSeq) return;
  $("preview").hidden = true;
  $("overview").hidden = true;
  $("stage-empty").hidden = false;
  $("stage-empty").innerHTML = `
    <strong>这一页还没有内容</strong>
    <span>展开左侧项目，点页面行尾的编辑图标或双击页面进画布。</span>`;
}

async function renderPreview(file, page, seq) {
  if (seq !== stageSeq) return;
  $("stage-empty").hidden = true;
  $("overview").hidden = true;
  const frame = $("preview");
  // 没有组件的页面是合法的空文档：直接给空态，不走渲染、不报错。
  const components = Array.isArray(page.snapshot?.components) ? page.snapshot.components : [];
  if (components.length === 0) {
    showBlank(page, seq);
    return;
  }
  // 首页预览必须是可交互的 runtime 页面：之前的 `render` 只返回静态 HTML，
  // Modal/Button 等点击都无效。这里直接嵌独立预览地址，并带上文件上下文。
  let preview = null;
  try {
    const info = await invoke("preview_url", { name: page.name });
    const url = new URL(info.url);
    url.searchParams.set("file", file.id);
    preview = url.toString();
  } catch (error) {
    if (seq !== stageSeq) return;
    const text = error instanceof Error ? error.message : String(error);
    frame.hidden = true;
    $("stage-empty").hidden = false;
    $("stage-empty").innerHTML = `<strong>预览服务不可用</strong><span>${escapeHtml(text)}</span>`;
    return;
  }
  if (seq !== stageSeq) return;
  frame.hidden = false;
  frame.removeAttribute("srcdoc");
  frame.src = preview;
}

async function renderStage() {
  const seq = (stageSeq += 1);
  renderCrumbs();
  const file = selectedFile();
  if (file === null) {
    showEmpty();
    return;
  }
  const page = selectedPage();
  if (page === null) {
    showOverview(file);
    return;
  }
  await renderPreview(file, page, seq);
}

// ---------- 对话框 ----------

function openDialog(dialog) {
  if (typeof dialog.showModal === "function") dialog.showModal();
  else dialog.setAttribute("open", "");
}

function closeDialog(dialog) {
  if (typeof dialog.close === "function") dialog.close();
  else dialog.removeAttribute("open");
}

function formDialog({ title, submit = "确定", fields }) {
  return new Promise((resolve) => {
    const dialog = $("form-dialog");
    $("form-title").textContent = title;
    $("form-submit").textContent = submit;
    $("form-body").innerHTML = fields
      .map(
        (field) => `
          <div class="field">
            <label for="field-${field.name}">${escapeHtml(field.label)}</label>
            <input id="field-${field.name}" name="${field.name}" value="${escapeHtml(
              field.value ?? "",
            )}" placeholder="${escapeHtml(field.placeholder ?? "")}" maxlength="${
              field.maxlength ?? 120
            }" ${field.required === false ? "" : "required"} />
          </div>`,
      )
      .join("");

    const cleanup = () => {
      dialog.removeEventListener("close", onClose);
      dialog.removeEventListener("submit", onSubmit);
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
      const data = Object.fromEntries(new FormData(event.target).entries());
      const values = {};
      for (const field of fields) values[field.name] = String(data[field.name] ?? "").trim();
      cleanup();
      closeDialog(dialog);
      resolve(values);
    };
    dialog.addEventListener("close", onClose);
    dialog.addEventListener("submit", onSubmit);
    $("form-cancel").addEventListener("click", onCancel);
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

async function fetchDescriptors() {
  const descriptors = await ui.hostRequest("editor/descriptors");
  // 能力描述符不带插件 manifest 的 dependencies；把可达插件的 manifest 取回附上，
  // 计划才能把「被调用插件 → manifest dependencies」也闭包进去。
  const plugins = {};
  const queue = [];
  for (const capability of descriptors?.capabilities ?? []) {
    if (typeof capability?.plugin === "string") queue.push(capability.plugin);
  }
  for (const flow of descriptors?.flows ?? []) {
    for (const dependency of flow?.dependencies ?? []) {
      if (dependency?.serviceKind !== "plugin") continue;
      const id = dependency?.service ?? dependency?.id;
      if (typeof id === "string") queue.push(id);
    }
  }
  const seen = new Set();
  while (queue.length > 0) {
    const id = queue.shift();
    if (seen.has(id)) continue;
    seen.add(id);
    try {
      const manifest = await ui.hostRequest(`plugins/${encodeURIComponent(id)}/manifest`);
      if (manifest === null || typeof manifest !== "object") continue;
      plugins[id] = manifest;
      for (const dependency of manifest.dependencies ?? []) {
        if (typeof dependency === "string") queue.push(dependency);
      }
    } catch {
      // 未安装的插件留给计划列为缺项，或由 flow 描述符的 dependency 补出版本。
    }
  }
  return { ...descriptors, plugins };
}

async function fetchFlowDefinition(id) {
  const response = await ui.hostRequest(`flows/${encodeURIComponent(id)}/definition`);
  const definition = response?.definition;
  if (definition === null || typeof definition !== "object") {
    throw new Error(`flow ${id} 没有定义`);
  }
  return definition;
}

/** 本机已安装版本经宿主 export 取 `.spk` 并传成 blob；取不到时留给后台走商城。 */
async function collectInstalledPackages(requirements) {
  const packages = [];
  const fields = {};
  let index = 0;
  for (const req of requirements ?? []) {
    try {
      const manifest = await ui.hostRequest(`plugins/${encodeURIComponent(req.id)}/manifest`);
      if (
        manifest?.id !== req.id ||
        manifest?.version !== req.version ||
        manifest?.platform !== req.platform
      ) {
        continue;
      }
      const response = await fetch(`/api/v1/export/${encodeURIComponent(req.id)}/spk`, {
        credentials: "same-origin",
        headers: { "x-svcd-csrf": "1" },
      });
      if (!response.ok) continue;
      const bytes = new Uint8Array(await response.arrayBuffer());
      const uploaded = await ui.uploadBlob(
        new File([bytes], `${req.id}-${req.version}-${req.platform}.spk`, {
          type: "application/octet-stream",
        }),
      );
      if (typeof uploaded?.id !== "string") continue;
      const field = `pkg${index}`;
      index += 1;
      fields[field] = ui.blobArg(uploaded.id);
      packages.push({ id: req.id, version: req.version, platform: req.platform, field });
    } catch {
      // 这个平台本机没有匹配版本；后台再按精确版本问商城。
    }
  }
  return { packages, fields };
}

async function refreshPublishPlan() {
  if (publishFileId === null) return;
  const meta = readPublishMeta();
  try {
    const descriptors = await fetchDescriptors();
    const plan = await invoke("publish_plan", {
      id: publishFileId,
      app: meta,
      descriptors,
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
    const thin = document.querySelector('input[name="publish-mode"][value="thin"]');
    if (thin !== null) thin.checked = true;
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
    toast("已保存应用元数据");
  } catch (error) {
    const host = $("publish-plan");
    host.classList.add("error");
    host.textContent = error instanceof Error ? error.message : String(error);
    fail(error);
  }
}

/** 仅导出工程 zip（发布走下面的 publish_app 闭环）。 */
async function runExport() {
  if (publishFileId === null) return;
  const meta = readPublishMeta();
  const mode = document.querySelector('input[name="publish-mode"]:checked')?.value ?? "thin";
  const button = $("publish-export");
  button.disabled = true;
  const host = $("publish-plan");
  try {
    host.className = "publish-plan";
    host.textContent = "正在保存元数据并检查…";
    await invoke("save_app_meta", { id: publishFileId, app: meta });
    await refresh();
    const descriptors = await fetchDescriptors();
    const plan = await invoke("publish_plan", {
      id: publishFileId,
      app: meta,
      descriptors,
    });
    renderPublishPlan(plan);
    if (!plan.ok) {
      toast("发布前检查未通过，先处理缺项");
      return;
    }
    host.textContent = "正在读取 flow 定义与依赖组件…";
    const flowDefinitions = {};
    for (const flow of plan.flows ?? []) {
      flowDefinitions[flow.id] = await fetchFlowDefinition(flow.id);
    }
    const { packages, fields } = await collectInstalledPackages(plan.requirements);
    host.textContent = "正在导出应用工程（依赖组件从本机导出或商城下载）…";
    const args = {
      id: publishFileId,
      mode,
      descriptors,
      flowDefinitions,
      packages,
      ...fields,
    };
    const result = await ui.invokeResult("publish_project", args, { timeoutMs: 600000 });
    if (result.isError) throw new Error(result.text || "导出失败");
    const blobId = result.structuredContent && result.structuredContent.$blob;
    if (typeof blobId === "string" && blobId !== "") {
      await ui.downloadBlob(blobId, { filename: `${meta.id}-${mode}.zip` });
      toast(`已导出 ${meta.id}-${mode}.zip`);
    }
    host.textContent = `已导出：${meta.id}（${mode === "fat" ? "完整包" : "精简包"}）`;
  } catch (error) {
    host.classList.add("error");
    host.textContent = error instanceof Error ? error.message : String(error);
    fail(error);
  } finally {
    button.disabled = false;
  }
}

async function runPublish() {
  if (publishFileId === null) return;
  const meta = readPublishMeta();
  const mode = document.querySelector('input[name="publish-mode"]:checked')?.value ?? "thin";
  const target = readPublishTarget();
  const button = $("publish-run");
  button.disabled = true;
  const host = $("publish-plan");
  try {
    host.className = "publish-plan";
    host.textContent = "正在检查发布目标与版本…";
    const descriptors = await fetchDescriptors();
    const plan = await invoke("publish_plan", {
      id: publishFileId,
      app: meta,
      descriptors,
      target,
    });
    renderPublishPlan(plan);
    if (!plan.ok || !plan.publish?.ok) {
      toast("发布前检查未通过，先处理缺项");
      return;
    }
    host.textContent = "正在读取 flow 定义与依赖组件…";
    const flowDefinitions = {};
    for (const flow of plan.flows ?? []) {
      flowDefinitions[flow.id] = await fetchFlowDefinition(flow.id);
    }
    const { packages, fields } = await collectInstalledPackages(plan.requirements);
    host.textContent = `正在构建并发布 ${meta.id}@${plan.publish.nextVersion}（${targetLabel(plan.publish.target)}）…`;
    const args = {
      id: publishFileId,
      mode,
      app: meta,
      target,
      descriptors,
      flowDefinitions,
      packages,
      ...fields,
    };
    const result = await ui.invokeResult("publish_app", args, { timeoutMs: 900000 });
    if (result.isError) throw new Error(result.text || "发布失败");
    const info = JSON.parse(result.text || "{}");
    const published = info.result ?? {};
    const where =
      published.mode === "pr"
        ? published.url || `${published.fork}:${published.branch}`
        : published.mode === "direct"
          ? `${published.url || published.target?.repo}@${published.branch}（${String(published.commit ?? "").slice(0, 8)}）`
          : info.target?.path || target.path || "(store 配置)";
    $("publish-version").value = info.version ?? meta.version;
    host.textContent = `已发布 ${info.appId}@${info.version} → ${where}`;
    toast(`已发布 ${info.appId}@${info.version}`);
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
$("publish-export").addEventListener("click", () => void runExport());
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
    toast("图标已上传，保存元数据后生效");
  } catch (error) {
    fail(error);
  }
});

// ---------- 操作 ----------

async function refresh() {
  await loadFiles();
  if (state.selected?.kind === "page") await loadDoc(state.selected.fileId).catch(() => null);
  renderTree();
  await renderStage();
  remember();
}

async function selectProject(id, { expand = true } = {}) {
  if (expand) state.expanded.add(id);
  state.selected = { kind: "project", fileId: id };
  await loadDoc(id).catch(() => null);
  renderTree();
  await renderStage();
  remember();
}

async function selectPage(fileId, page) {
  state.expanded.add(fileId);
  state.selected = { kind: "page", fileId, page };
  await loadDoc(fileId).catch(() => null);
  renderTree();
  await renderStage();
  remember();
}

function openEditor(fileId, page) {
  if (fileId === undefined) return;
  const query = new URLSearchParams({ file: fileId });
  if (typeof page === "string" && page !== "") query.set("page", page);
  window.location.href = `editor/index.html?${query.toString()}`;
}

async function newProject() {
  const values = await formDialog({
    title: "新建项目",
    submit: "创建",
    fields: [{ name: "name", label: "项目名称", value: "", placeholder: "例如 官网首页" }],
  });
  if (values === null || values.name === "") return;
  setBusy(true);
  try {
    const taken = new Set(state.files.map((file) => file.id));
    const created = await invoke("create_file", {
      id: uniqueId(slug(values.name), taken),
      name: values.name,
    });
    await loadFiles();
    await selectProject(created.id);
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
    toast(`已重命名页面 ${name}`);
    remember();
  } catch (error) {
    toast(`重命名页面失败：${error instanceof Error ? error.message : String(error)}`);
  } finally {
    setBusy(false);
  }
}

async function exportProject(file) {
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
  toast(`已导出 ${file.name}.wxui`);
}

async function renameProject(file) {
  const values = await formDialog({
    title: "重命名项目",
    submit: "保存",
    fields: [{ name: "name", label: "项目名称", value: file.name }],
  });
  if (values === null || values.name === "" || values.name === file.name) return;
  setBusy(true);
  try {
    const doc = await loadDoc(file.id);
    await invoke("save_file", {
      id: file.id,
      name: values.name,
      pages: doc.pages,
      expectedRevision: file.revision,
    });
    state.docs.delete(file.id);
    await refresh();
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
    text: `删除「${file.name}」及其全部页面和版本？这个操作不能撤销。`,
  });
  if (!ok) return;
  setBusy(true);
  try {
    await invoke("delete_file", { id: file.id });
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
    if (payload === null || typeof payload !== "object" || !Array.isArray(payload.pages)) {
      throw new Error("不是 WebxUI 项目文件（缺 pages）");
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
        toast(`已覆盖 ${existing.name}`);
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

// ---------- 事件 ----------

$("tree").addEventListener("click", async (event) => {
  const action = event.target.closest("[data-action]");
  const row = event.target.closest(".row");
  if (row === null || state.busy) return;
  const fileId = row.dataset.id;
  if (action !== null) {
    event.stopPropagation();
    const name = action.dataset.action;
    const file = state.files.find((entry) => entry.id === fileId);
    if (file === undefined) return;
    if (name === "toggle") {
      if (state.expanded.has(fileId)) state.expanded.delete(fileId);
      else state.expanded.add(fileId);
      await loadDoc(fileId).catch(() => null);
      renderTree();
      remember();
      return;
    }
    if (name === "new-page") return void newPage(fileId);
    if (name === "publish") return void openPublishDialog(file);
    if (name === "export") return void exportProject(file);
    if (name === "rename") return void renameProject(file);
    if (name === "rename-page") return void renamePage(file, row.dataset.page);
    if (name === "delete") return void deleteProject(file);
    if (name === "edit") return openEditor(fileId, row.dataset.page);
    if (name === "delete-page") return void deletePage(fileId, row.dataset.page);
    return;
  }
  if (row.dataset.kind === "page") await selectPage(fileId, row.dataset.page);
  else await selectProject(fileId);
});

$("tree").addEventListener("dblclick", (event) => {
  const row = event.target.closest(".row");
  if (row !== null) openEditor(row.dataset.id, row.dataset.page);
});

$("tree").addEventListener("keydown", (event) => {
  const row = event.target.closest(".row");
  if (row === null) return;
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    row.click();
  }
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
    if (state.selected !== null && state.files.some((file) => file.id === state.selected.fileId)) {
      await loadDoc(state.selected.fileId).catch(() => null);
    } else {
      state.selected = state.files[0] === undefined ? null : { kind: "project", fileId: state.files[0].id };
      if (state.selected !== null) {
        state.expanded.add(state.selected.fileId);
        await loadDoc(state.selected.fileId).catch(() => null);
      }
    }
    renderTree();
    await renderStage();
  } catch (error) {
    fail(error);
  }
}

void boot();
