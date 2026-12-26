// 交付工作台页面（票 09）：只渲染服务端事实并调用 wb_* 能力；不在页面里
// 维护第二份流程状态。流程/待办语义见 docs/adr/0015-workbench-ui.md。

import { pluginUI } from "./plugin-ui.mjs";
import {
  decisionAnswer,
  decisionOpenArgs,
  errorMessage,
  gateRows,
  nextStageLabel,
  progressRows,
  projectCreateArgs,
  ticketRows,
} from "./workbench-model.mjs";

const ui = pluginUI();
const $ = (id) => document.getElementById(id);
const state = {
  projects: [],
  selected: null,
  progress: null,
  decisions: [],
  tickets: [],
  requirement: null,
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
  const match = /(?:^|[#&])project=([^&]+)/.exec(location.hash || "");
  return match ? decodeURIComponent(match[1]) : null;
}

function writeHashProject(id) {
  const next = id ? `#project=${encodeURIComponent(id)}` : "";
  if (location.hash !== next) history.replaceState(null, "", next || location.pathname + location.search);
}

function renderProjects() {
  const list = $("wb-projects");
  list.replaceChildren();
  for (const project of state.projects) {
    const item = document.createElement("li");
    const title = document.createElement("p");
    title.className = "wb-item-title";
    title.textContent = project.title || project.id;
    const badge = document.createElement("span");
    badge.className = "wb-badge";
    badge.textContent = project.kind === "complex" ? "复杂" : "简单";
    title.append(badge);
    if (project.id === state.selected) {
      const current = document.createElement("span");
      current.className = "wb-badge pending";
      current.textContent = "当前";
      title.append(current);
    }
    const meta = document.createElement("p");
    meta.className = "wb-meta";
    meta.textContent = project.workspace;
    const open = document.createElement("button");
    open.type = "button";
    open.className = "wb-btn";
    open.textContent = "打开";
    open.setAttribute("aria-label", `打开项目 ${project.title || project.id}`);
    open.addEventListener("click", () => selectProject(project.id));
    item.append(title, meta, open);
    list.append(item);
  }
  $("wb-projects-empty").hidden = state.projects.length > 0;
}

function renderProgress() {
  const progress = state.progress;
  $("wb-current-stage").textContent = progress
    ? `当前阶段：${nextStageLabel(progress)} · 修订 ${progress.revision || "—"}`
    : "";
  const stages = $("wb-stages");
  stages.replaceChildren();
  for (const stage of progressRows(progress)) {
    const item = document.createElement("li");
    item.textContent = `${stage.done ? "✓ " : ""}${stage.label}`;
    if (stage.done) item.className = "done";
    stages.append(item);
  }
  const gates = $("wb-gates");
  gates.replaceChildren();
  for (const gate of gateRows(progress)) {
    const item = document.createElement("li");
    item.textContent = `${gate.id} ${gate.label}：${gate.done ? "已通过" : "未通过"}`;
    if (gate.done) item.className = "done";
    gates.append(item);
  }
}

function renderDecisions() {
  const list = $("wb-decisions");
  list.replaceChildren();
  const decisions = state.decisions;
  const pending = decisions.filter((row) => row.status === "pending").length;
  $("wb-decisions-count").textContent = `待决定 ${pending} · 共 ${decisions.length}`;
  $("wb-decisions-empty").hidden = decisions.length > 0;
  const statusText = { pending: "待决定", resolved: "已决定", cancelled: "已取消" };
  for (const decision of decisions) {
    const item = document.createElement("li");
    const title = document.createElement("p");
    title.className = "wb-item-title";
    title.textContent = decision.question || decision.id;
    const badge = document.createElement("span");
    badge.className = "wb-badge " + (decision.status === "pending" ? "pending" : "done");
    badge.textContent = statusText[decision.status] || decision.status;
    title.append(badge);
    item.append(title);
    if (decision.ai_recommendation?.answer) {
      const rec = document.createElement("p");
      rec.className = "wb-meta";
      rec.textContent = `AI 建议：${JSON.stringify(decision.ai_recommendation.answer)}`;
      item.append(rec);
    }
    if (decision.status === "pending") {
      const options = document.createElement("fieldset");
      options.className = "wb-options";
      const legend = document.createElement("legend");
      legend.textContent = "选择答案";
      options.append(legend);
      for (const option of decision.options || []) {
        const label = document.createElement("label");
        const input = document.createElement("input");
        input.type = "radio";
        input.name = `decision-${decision.id}`;
        input.value = option.id;
        label.append(input, document.createTextNode(option.label || option.id));
        options.append(label);
      }
      item.append(options);
      if (decision.allow_free_text) {
        const freeLabel = document.createElement("label");
        freeLabel.textContent = "自由文本";
        const free = document.createElement("input");
        free.type = "text";
        free.placeholder = "也可以直接填写自己的答案";
        free.dataset.role = "free-text";
        freeLabel.append(free);
        item.append(freeLabel);
      }
      const actions = document.createElement("div");
      actions.className = "wb-actions";
      const resolve = document.createElement("button");
      resolve.type = "button";
      resolve.className = "wb-btn primary";
      resolve.textContent = "提交决定";
      resolve.addEventListener("click", () =>
        run(async () => {
          const checked = item.querySelector(`input[name="decision-${CSS.escape(decision.id)}"]:checked`);
          const free = item.querySelector('[data-role="free-text"]');
          const answer = decisionAnswer(decision, {
            optionId: checked?.value || "",
            freeText: free?.value || "",
          });
          await call("wb_decisions_resolve", {
            project_id: state.selected,
            id: decision.id,
            answer,
            source: "human",
          });
          await loadSelected();
        }),
      );
      actions.append(resolve);
      item.append(actions);
    } else {
      const actions = document.createElement("div");
      actions.className = "wb-actions";
      const reopen = document.createElement("button");
      reopen.type = "button";
      reopen.className = "wb-btn";
      reopen.textContent = "重开";
      reopen.addEventListener("click", () =>
        run(async () => {
          await call("wb_decisions_reopen", { project_id: state.selected, id: decision.id });
          await loadSelected();
        }),
      );
      actions.append(reopen);
      item.append(actions);
    }
    list.append(item);
  }
}

function renderTickets() {
  const list = $("wb-tickets");
  list.replaceChildren();
  const rows = ticketRows(state.tickets);
  const done = rows.filter((row) => row.status === "done").length;
  $("wb-tickets-meta").textContent = rows.length ? `完成 ${done}/${rows.length}` : "";
  $("wb-tickets-empty").hidden = rows.length > 0;
  for (const ticket of rows) {
    const item = document.createElement("li");
    const title = document.createElement("p");
    title.className = "wb-item-title";
    title.textContent = `${ticket.id} ${ticket.title}`;
    const badge = document.createElement("span");
    badge.className = "wb-badge " + (ticket.status === "done" ? "done" : "pending");
    badge.textContent = ticket.statusLabel;
    title.append(badge);
    item.append(title);
    if (ticket.blockers.length) {
      const blockers = document.createElement("p");
      blockers.className = "wb-meta";
      blockers.textContent = `阻塞于：${ticket.blockers.join(", ")}`;
      item.append(blockers);
    }
    list.append(item);
  }
}

async function loadSelected() {
  const project = selectedProject();
  $("wb-no-project").hidden = Boolean(project);
  $("wb-project-view").hidden = !project;
  if (!project) {
    renderProjects();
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
    state.tickets = [];
    renderProgress();
    renderDecisions();
    renderTickets();
    $("wb-requirement").disabled = true;
    $("wb-save-requirement").disabled = true;
    $("wb-requirement").value = "";
    $("wb-requirement-meta").textContent = "简单项目不进入需求/流水线；需要时先升级为复杂项目。";
    renderProjects();
    return;
  }
  const [progress, decisions, tickets, requirement] = await Promise.all([
    call("wb_progress_get", { project_id: project.id }),
    call("wb_decisions_list", { project_id: project.id }),
    call("wb_tickets_list", { project_id: project.id }),
    call("wb_artifact_get", { project_id: project.id, kind: "requirement" }).catch(() => null),
  ]);
  state.progress = progress;
  state.decisions = decisions.decisions || [];
  state.tickets = tickets.tickets || [];
  state.requirement = requirement;
  renderProgress();
  renderDecisions();
  renderTickets();
  $("wb-requirement").disabled = false;
  $("wb-save-requirement").disabled = false;
  const content = requirement?.artifact?.content;
  $("wb-requirement").value = typeof content === "string" ? content : content ? JSON.stringify(content, null, 2) : "";
  $("wb-requirement-meta").textContent = requirement
    ? `已保存修订 ${requirement.revision}`
    : "还没有需求工件";
  renderProjects();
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
$("wb-save-requirement").addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    await call("wb_artifact_put", {
      project_id: state.selected,
      kind: "requirement",
      content: $("wb-requirement").value,
      message: "chore: update requirement",
    });
    await loadSelected();
  }),
);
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

// 工作台事件只触发刷新（节流），不把事件当事实源。
let refreshTimer = null;
try {
  ui.subscribe({
    onMessage: (method, params) => {
      const isWorkbench =
        method === "notifications/message" &&
        params?.type === "workbench/event" &&
        (!state.selected || !params.project_id || params.project_id === state.selected);
      if (!isWorkbench) return;
      clearTimeout(refreshTimer);
      refreshTimer = setTimeout(() => refresh(), 300);
    },
  });
} catch {
  // SSE 不可用时不阻塞页面，仍可手动刷新。
}

refresh();
document.documentElement.dataset.workbenchReady = "1";
