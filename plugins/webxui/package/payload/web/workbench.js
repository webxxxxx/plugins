// 交付工作台页面（票 09）：只负责状态、RPC 调用与事件编排；DOM 渲染在
// workbench-view.mjs，路由在 workbench-routes.mjs，纯逻辑在 workbench-model.mjs。
// 流程/待办语义见 docs/adr/0015-workbench-ui.md。

import { pluginUI } from "./plugin-ui.mjs";
import {
  decisionAnswer,
  decisionOpenArgs,
  errorMessage,
  parseRequirementContent,
  projectCreateArgs,
  requirementContentForSave,
  validateRequirementFiles,
} from "./workbench-model.mjs";
import { buildWorkbenchPath, matchWorkbenchPath } from "./workbench-routes.mjs";
import { syncSystemTheme } from "./workbench-theme.mjs";
import {
  renderDecisions,
  renderProgress,
  renderProjects,
  renderRequirementAttachments,
  renderTickets,
} from "./workbench-view.mjs";

const ui = pluginUI();
const $ = (id) => document.getElementById(id);
const urlParams = new URLSearchParams(location.search);
const embedded = urlParams.get("embed") === "1";
const requestedProject = urlParams.get("project");
const requestedTab = ["requirement", "prototype", "development", "release"].includes(
  urlParams.get("tab") || "",
)
  ? urlParams.get("tab")
  : "requirement";
if (embedded) document.getElementById("wb-app")?.classList.add("wb-embed");
const state = {
  projects: [],
  selected: requestedProject || null,
  progress: null,
  decisions: [],
  decisionsJson: null,
  tickets: [],
  requirement: null,
  requirementAttachments: [],
  requirementFiles: [],
};

async function call(name, args = {}) {
  const text = await ui.invoke(name, args);
  return JSON.parse(text);
}

function showError(error) {
  const box = $("wb-error");
  if (!error) {
    box.hidden = true;
    box.textContent = "";
    return;
  }
  box.hidden = false;
  box.textContent = errorMessage(error);
}

let runChain = Promise.resolve();

function run(action) {
  // 串行排队而不是丢弃：页面初次加载/刷新进行中时用户点创建，也要按顺序执行。
  const next = runChain.then(async () => {
    showError(null);
    try {
      await action();
    } catch (error) {
      showError(error);
    }
  });
  runChain = next.catch(() => {});
  return next;
}

function selectedProject() {
  return state.projects.find((project) => project.id === state.selected) || null;
}

function readHashProject() {
  const route = matchWorkbenchPath(location.hash);
  return route?.name === "project" ? route.params.id : null;
}

function writeHashProject(id) {
  if (embedded) return;
  const next = buildWorkbenchPath("project", { id });
  if (location.hash !== next) history.replaceState(null, "", next || location.pathname + location.search);
}

let activeTab = requestedTab;

function setActiveTab(tab) {
  activeTab = tab;
  for (const button of $("wb-project-tabs")?.querySelectorAll("[data-wb-tab]") ?? []) {
    const active = button.dataset.wbTab === tab;
    button.classList.toggle("active", active);
    button.setAttribute("aria-selected", String(active));
  }
  for (const panel of document.querySelectorAll("[data-wb-panel]")) {
    panel.hidden = panel.dataset.wbPanel !== tab;
  }
}

function updateTodoBadge() {
  const pending = (state.decisions || []).filter((row) => row.status === "pending").length;
  const badge = $("wb-todo-badge");
  if (!badge) return;
  badge.textContent = String(pending);
  badge.hidden = pending === 0;
}

const decisionHandlers = {
  onResolve(decision, input) {
    run(async () => {
      const answer = decisionAnswer(decision, input);
      await call("wb_decisions_resolve", {
        project_id: state.selected,
        id: decision.id,
        answer,
        source: "human",
      });
      await loadSelected();
    });
  },
  onReopen(decision) {
    run(async () => {
      await call("wb_decisions_reopen", { project_id: state.selected, id: decision.id });
      await loadSelected();
    });
  },
};

function renderProjectList() {
  renderProjects(state.projects, state.selected, { onSelectProject: selectProject });
}

function renderRequirementAttachmentList() {
  renderRequirementAttachments(state.requirementAttachments, state.requirementFiles, {
    onRemoveExisting(index) {
      state.requirementAttachments.splice(index, 1);
      renderRequirementAttachmentList();
    },
    onRemovePending(index) {
      state.requirementFiles.splice(index, 1);
      renderRequirementAttachmentList();
    },
  });
}

function addRequirementFiles(files) {
  const project = selectedProject();
  if (!project || project.kind !== "complex") return;
  const check = validateRequirementFiles(
    state.requirementAttachments.length + state.requirementFiles.length,
    files,
  );
  if (!check.ok) {
    showError(check.error);
    return;
  }
  state.requirementFiles.push(...files);
  showError(null);
  renderRequirementAttachmentList();
}

function captureDecisionDrafts() {
  const drafts = new Map();
  const root = $("wb-decisions");
  if (!root) return drafts;
  for (const item of root.querySelectorAll("li[data-decision-id]")) {
    const id = item.dataset.decisionId;
    const checks = [
      ...item.querySelectorAll('input[type="radio"]:checked, input[type="checkbox"]:checked'),
    ].map((input) => `${input.name}\u0000${input.value}`);
    const free = item.querySelector('[data-role="free-text"]')?.value || "";
    if (checks.length > 0 || free) drafts.set(id, { checks, free });
  }
  return drafts;
}

function restoreDecisionDrafts(drafts) {
  if (!drafts || drafts.size === 0) return;
  for (const item of $("wb-decisions").querySelectorAll("li[data-decision-id]")) {
    const draft = drafts.get(item.dataset.decisionId);
    if (!draft) continue;
    for (const input of item.querySelectorAll('input[type="radio"], input[type="checkbox"]')) {
      if (draft.checks.includes(`${input.name}\u0000${input.value}`)) input.checked = true;
    }
    const free = item.querySelector('[data-role="free-text"]');
    if (free && draft.free) free.value = draft.free;
  }
}

function renderDecisionList({ preserve = false } = {}) {
  const drafts = preserve ? captureDecisionDrafts() : null;
  renderDecisions(state.decisions, decisionHandlers);
  if (drafts) restoreDecisionDrafts(drafts);
  updateTodoBadge();
}

async function refreshDecisions() {
  const project = selectedProject();
  if (!project || project.kind !== "complex") return;
  const listed = await call("wb_decisions_list", { project_id: project.id });
  const next = listed.decisions || [];
  const decisionsJson = JSON.stringify(next);
  if (decisionsJson === state.decisionsJson) return;
  state.decisions = next;
  state.decisionsJson = decisionsJson;
  renderDecisionList({ preserve: true });
  updateTodoBadge();
  const progress = await call("wb_progress_get", { project_id: project.id }).catch(() => null);
  if (progress) {
    state.progress = progress;
    renderProgress(progress);
  }
}

async function loadSelected() {
  const project = selectedProject();
  $("wb-no-project").hidden = Boolean(project);
  $("wb-project-view").hidden = !project;
  $("wb-pipeline-meta").textContent = "";
  if (!project) {
    renderProjectList();
    return;
  }
  $("wb-project-title").textContent = project.title || project.id;
  $("wb-project-meta").textContent = `${project.id} · ${project.kind} · ${project.workspace}`;
  $("wb-upgrade").hidden = project.kind !== "simple";
  $("wb-open-editor").href = "index.html";
  const complex = project.kind === "complex";
  if (!complex) {
    state.progress = null;
    state.decisions = [];
    state.decisionsJson = "";
    state.tickets = [];
    renderProgress(state.progress);
    renderDecisionList();
    updateTodoBadge();
    renderTickets(state.tickets);
    $("wb-prototype-meta").textContent = "简单项目不进入原型阶段";
    $("wb-prototype-pages").replaceChildren();
    $("wb-prototype-editor").value = "";
    $("wb-prototype-editor").disabled = true;
    $("wb-submit-prototype").disabled = true;
    $("wb-release-meta").textContent = "简单项目使用 WebXUI 编辑器里的发布入口";
    $("wb-releases").replaceChildren();
    $("wb-releases-empty").hidden = false;
    $("wb-requirement").disabled = true;
    $("wb-save-requirement").disabled = true;
    $("wb-start-pipeline").disabled = true;
    $("wb-add-requirement-files").disabled = true;
    $("wb-requirement-files").disabled = true;
    $("wb-requirement").value = "";
    state.requirementAttachments = [];
    state.requirementFiles = [];
    renderRequirementAttachmentList();
    $("wb-requirement-meta").textContent = "简单项目不进入需求/流水线；需要时先升级为复杂项目。";
    renderProjectList();
    return;
  }
  const [progress, decisions, tickets, requirement, prototype, releases] = await Promise.all([
    call("wb_progress_get", { project_id: project.id }),
    call("wb_decisions_list", { project_id: project.id }),
    call("wb_tickets_list", { project_id: project.id }),
    call("wb_artifact_get", { project_id: project.id, kind: "requirement" }).catch(() => null),
    call("wb_artifact_get", { project_id: project.id, kind: "prototype" }).catch(() => null),
    call("wb_releases_list", { project_id: project.id }).catch(() => null),
  ]);
  state.progress = progress;
  const nextDecisions = decisions.decisions || [];
  const decisionsJson = JSON.stringify(nextDecisions);
  const decisionsChanged = decisionsJson !== state.decisionsJson;
  state.decisions = nextDecisions;
  state.decisionsJson = decisionsJson;
  state.tickets = tickets.tickets || [];
  state.requirement = requirement;
  renderProgress(state.progress);
  if (decisionsChanged) renderDecisionList({ preserve: true });
  renderTickets(state.tickets);
  $("wb-requirement").disabled = false;
  $("wb-save-requirement").disabled = false;
  $("wb-start-pipeline").disabled = false;
  $("wb-add-requirement-files").disabled = false;
  $("wb-requirement-files").disabled = false;
  const parsedRequirement = parseRequirementContent(requirement?.artifact?.content);
  state.requirementAttachments = parsedRequirement.attachments;
  state.requirementFiles = [];
  $("wb-requirement").value = parsedRequirement.text;
  renderRequirementAttachmentList();
  $("wb-requirement-meta").textContent = requirement
    ? `已保存修订 ${requirement.revision}`
    : "还没有需求工件";
  const prototypeContent = prototype?.artifact?.content;
  const prototypePages = Array.isArray(prototypeContent?.pages) ? prototypeContent.pages : [];
  $("wb-prototype-meta").textContent = prototype
    ? `原型工件 ${prototypePages.length} 页 · 修订 ${prototype.revision}`
    : "还没有原型工件";
  $("wb-prototype-pages").replaceChildren(
    ...prototypePages.map((page) => {
      const item = document.createElement("li");
      item.textContent = `${page.title || page.name || "未命名页面"}${page.name ? ` · ${page.name}` : ""}`;
      return item;
    }),
  );
  $("wb-prototype-editor").value = prototypeContent
    ? JSON.stringify(prototypeContent, null, 2)
    : "";
  $("wb-prototype-editor").disabled = !prototype;
  $("wb-submit-prototype").disabled = !prototype;
  $("wb-prototype-submit-meta").textContent = "";
  const releaseRows = Array.isArray(releases?.releases) ? releases.releases : [];
  $("wb-release-meta").textContent = releaseRows.length
    ? `已发布 ${releaseRows.length} 个版本`
    : "还没有发布记录";
  $("wb-releases-empty").hidden = releaseRows.length > 0;
  $("wb-releases").replaceChildren(
    ...releaseRows
      .slice()
      .reverse()
      .map((row) => {
        const item = document.createElement("li");
        item.textContent = `${row.version || "?"} · ${row.publishedAtMs ? new Date(row.publishedAtMs).toLocaleString() : ""}`;
        return item;
      }),
  );
  updateTodoBadge();
  renderProjectList();
}

async function selectProject(id) {
  state.selected = id;
  writeHashProject(id);
  await run(async () => {
    await loadSelected();
  });
}

async function refreshNow() {
  const listed = await call("wb_project_list");
  state.projects = listed.projects || [];
  if (state.selected && !state.projects.some((project) => project.id === state.selected)) {
    state.selected = null;
    writeHashProject(null);
  }
  if (!state.selected) {
    const fromHash = readHashProject();
    if (fromHash && state.projects.some((project) => project.id === fromHash)) {
      state.selected = fromHash;
    } else if (state.projects.length === 1) {
      state.selected = state.projects[0].id;
      writeHashProject(state.selected);
    }
  }
  await loadSelected();
}

async function refresh() {
  await run(async () => {
    await refreshNow();
  });
}

$("wb-refresh").addEventListener("click", () => refresh());
$("wb-create-form").addEventListener("submit", (event) => {
  event.preventDefault();
  run(async () => {
    const args = projectCreateArgs({
      workspace: $("wb-workspace").value,
      title: $("wb-title").value,
      kind: $("wb-kind").value,
    });
    const created = await call("wb_project_create", args);
    $("wb-create-form").reset();
    state.selected = created.project.id;
    writeHashProject(state.selected);
    await refreshNow();
  });
});
$("wb-upgrade").addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    if (!confirm("升级为复杂项目会新增 .workbench 与 .scratch 目录，已有页面/表/文件保留。继续？")) return;
    await call("wb_project_upgrade", { project_id: state.selected });
    await refreshNow();
  }),
);
async function startPipeline() {
  if (!state.selected) return;
  const started = await call("wb_pipeline_start", { project_id: state.selected });
  await loadSelected();
  $("wb-pipeline-meta").textContent = started.started ? "流程已启动" : "流程已在进行中";
}

$("wb-save-requirement").addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    const attachments = [...state.requirementAttachments];
    for (const file of [...state.requirementFiles]) {
      const blob = await ui.uploadBlob(file);
      const uploaded = await call("wb_artifact_attach", {
        project_id: state.selected,
        kind: "requirement",
        name: file.name || "attachment",
        mime: file.type || "application/octet-stream",
        blob: ui.blobArg(blob.id),
      });
      if (!uploaded.attachment) throw new Error("附件上传没有返回附件元数据");
      attachments.push(uploaded.attachment);
    }
    const content = requirementContentForSave($("wb-requirement").value, attachments);
    await call("wb_artifact_put", {
      project_id: state.selected,
      kind: "requirement",
      content,
      message: "chore: update requirement",
    });
    state.requirementFiles = [];
    await loadSelected();
    await startPipeline();
  }),
);
$("wb-start-pipeline").addEventListener("click", () =>
  run(async () => {
    await startPipeline();
  }),
);
$("wb-add-requirement-files").addEventListener("click", () =>
  $("wb-requirement-files").click(),
);
$("wb-requirement-files").addEventListener("change", (event) => {
  const files = Array.from(event.target.files ?? []);
  event.target.value = "";
  addRequirementFiles(files);
});
$("wb-requirement").addEventListener("paste", (event) => {
  const files = Array.from(event.clipboardData?.files ?? []);
  if (files.length === 0) return;
  event.preventDefault();
  addRequirementFiles(files);
});
$("wb-decision-form").addEventListener("submit", (event) => {
  event.preventDefault();
  run(async () => {
    const args = decisionOpenArgs(state.selected, {
      question: $("wb-decision-question").value,
      options: $("wb-decision-options").value,
      allowFreeText: $("wb-decision-free").checked,
    });
    await call("wb_decisions_open", args);
    $("wb-decision-form").reset();
    await loadSelected();
  });
});
window.addEventListener("hashchange", () => {
  const fromHash = readHashProject();
  if (fromHash && fromHash !== state.selected) {
    state.selected = fromHash;
    run(async () => loadSelected());
  }
});

// 工作台事件只触发必要的刷新（节流），不把事件当事实源。
let refreshTimer = null;
let pendingRefresh = null;
function scheduleWorkbenchRefresh(kind) {
  if (kind === "full") pendingRefresh = "full";
  else if (!pendingRefresh) pendingRefresh = kind;
  if (refreshTimer) return;
  refreshTimer = setTimeout(async () => {
    const next = pendingRefresh;
    pendingRefresh = null;
    refreshTimer = null;
    if (next === "decisions") {
      await run(async () => {
        await refreshDecisions();
      });
    } else {
      await refresh();
    }
  }, 300);
}
try {
  ui.subscribe({
    onMessage: (method, params) => {
      const isWorkbench =
        method === "notifications/message" &&
        params?.type === "workbench/event" &&
        (!state.selected || !params.project_id || params.project_id === state.selected);
      if (!isWorkbench) return;
      if (
        params.event === "agent.approval.checked" ||
        params.event === "agent.interaction.checked"
      ) {
        scheduleWorkbenchRefresh("decisions");
      } else {
        scheduleWorkbenchRefresh("full");
      }
    },
  });
} catch {
  // SSE 不可用时不阻塞页面，仍可手动刷新。
}

$("wb-project-tabs")?.addEventListener("click", (event) => {
  const button = event.target.closest("[data-wb-tab]");
  if (!button) return;
  setActiveTab(button.dataset.wbTab);
});
$("wb-submit-prototype")?.addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    try {
      let content;
      const raw = $("wb-prototype-editor").value.trim();
      if (raw) {
        content = JSON.parse(raw);
        if (!content || typeof content !== "object" || Array.isArray(content)) {
          throw new Error("原型内容必须是 JSON 对象");
        }
      }
      const result = await call("wb_prototype_submit", {
        project_id: state.selected,
        ...(content ? { content } : {}),
      });
      await loadSelected();
      $("wb-prototype-submit-meta").textContent = result.submitted?.submitted
        ? "已提交，等待 G2"
        : "已提交原型";
    } catch (error) {
      $("wb-prototype-submit-meta").textContent = errorMessage(error);
    }
  }),
);
$("wb-todo-toggle")?.addEventListener("click", () => {
  const drawer = $("wb-todo-drawer");
  if (!drawer) return;
  const open = drawer.hidden;
  drawer.hidden = !open;
  $("wb-todo-toggle").setAttribute("aria-expanded", String(open));
});
$("wb-todo-close")?.addEventListener("click", () => {
  $("wb-todo-drawer").hidden = true;
  $("wb-todo-toggle")?.setAttribute("aria-expanded", "false");
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && !$("wb-todo-drawer")?.hidden) {
    $("wb-todo-drawer").hidden = true;
    $("wb-todo-toggle")?.setAttribute("aria-expanded", "false");
  }
});
setActiveTab(activeTab);
syncSystemTheme();
refresh();
document.documentElement.dataset.workbenchReady = "1";
