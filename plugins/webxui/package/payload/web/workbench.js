// 交付工作台页面（票 09）：只负责状态、RPC 调用与事件编排；DOM 渲染在
// workbench-view.mjs，路由在 workbench-routes.mjs，纯逻辑在 workbench-model.mjs。
// 流程/待办语义见 docs/adr/0015-workbench-ui.md。

import { pluginUI } from "./plugin-ui.mjs";
import { createOperationRunner } from "./workbench-operation.mjs";
import {
  AUTO_APPROVAL_STAGES,
  autoApprovalSettings,
  decisionAnswer,
  errorMessage,
  projectCreateArgs,
  prototypeEntryPolicy,
  prototypeProjectMode,
  prototypeReviewClosed,
  releaseFixedOptions,
} from "./workbench-model.mjs";
import {
  hideRequirementDeckDetail,
  hideRequirementEditor,
  renderRequirementDeckDetail,
  renderRequirementDetail,
  renderRequirementEditor,
  renderRequirementList,
  selectedBlockers,
} from "./workbench-requirements.mjs";
import {
  hidePrototypePageEditor,
  readPrototypePageForm,
  renderPrototypePageEditor,
  renderPrototypePages,
} from "./workbench-prototype.mjs";
import { buildWorkbenchPath, matchWorkbenchPath } from "./workbench-routes.mjs";
import { popDetailStack, pushDetailStack } from "./workbench-model.mjs";
import { syncSystemTheme } from "./workbench-theme.mjs";
import { renderDecisions, renderProjects } from "./workbench-view.mjs";
import { iconButton } from "./workbench-icons.mjs";
import { bindDialogDismiss, closeDialog, openDialog } from "./dialogs.mjs";
import { isImageAttachment, renderAttachmentList } from "./workbench-attachments.mjs";
import {
  renderReleaseDetail,
  renderReleaseDetailEmpty,
  renderTicketDetail,
  renderTicketDetailEmpty,
} from "./workbench-details.mjs";
import {
  hideWorkItemForm,
  readWorkItemForm,
  renderWorkItemForm,
  renderWorkItems,
} from "./workbench-workitems.mjs";
import { createFlowRequestsController } from "./workbench-requests-controller.mjs";
import { bindFlowRequestEvents, renderFlowRequests } from "./workbench-requests-view.mjs";

bindDialogDismiss(document);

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
  pendingDecisions: [],
  historyDecisions: [],
  decisionCounts: { pending: 0, history: 0 },
  historyOffset: 0,
  historyHasMore: false,
  historyLoaded: false,
  historyLoading: false,
  historyProject: null,
  decisionsJson: null,
  tickets: [],
  requirements: [],
  selectedRequirementId: null,
  requirementEditingId: null,
  prototypePages: [],
  prototypeRequirementId: null,
  prototypeEditingName: null,
  releasePrepare: null,
  releases: [],
  projectWorkspace: null,
  detail: null,
  detailStack: [],
  ticketDetail: null,
  decisionFilter: "pending",
  requirementPendingFiles: [],
  requirementExistingAttachments: [],
  requirementRemovedAttachments: [],
  workItemPendingFiles: [],
  attachmentPreviewUrl: null,
  projectSettingsProject: null,
};

const flowRequests = createFlowRequestsController({
  request: (path, init) => ui.hostRequest(path, init),
  onChange: () => {
    renderFlowRequestList();
    updateTodoBadge();
  },
});

function renderFlowRequestList() {
  renderFlowRequests(flowRequests);
}

bindFlowRequestEvents($("wb-flow-requests"), flowRequests, {
  onToast: (message) => showToast(message, { type: "success" }),
});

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

function showToast(message, { type = "info", duration = 2200 } = {}) {
  const region = $("wb-toast-region");
  if (!region || !message) return;
  while (region.children.length >= 3) region.firstElementChild?.remove();
  const toast = document.createElement("div");
  toast.className = `wb-toast ${type}`;
  toast.textContent = errorMessage(message);
  region.append(toast);
  requestAnimationFrame(() => toast.classList.add("show"));
  setTimeout(() => {
    toast.classList.remove("show");
    setTimeout(() => toast.remove(), 220);
  }, duration);
}

function markBusyControls() {
  for (const control of document.querySelectorAll("button, a.wb-btn")) {
    if (control.closest("#wb-confirm-dialog")) continue;
    if (control.disabled === true) continue;
    if (control.hasAttribute("aria-disabled")) continue;
    control.setAttribute("aria-disabled", "true");
    control.dataset.wbBusyDisabled = "1";
  }
}

function clearBusyControls() {
  for (const control of document.querySelectorAll('[data-wb-busy-disabled="1"]')) {
    control.removeAttribute("aria-disabled");
    delete control.dataset.wbBusyDisabled;
  }
}

function setWorkbenchBusy(busy) {
  document.documentElement.classList.toggle("wb-busy", busy);
  $("wb-app")?.setAttribute("aria-busy", String(busy));
  for (const bar of document.querySelectorAll("[data-wb-progress]")) bar.hidden = !busy;
  if (busy) markBusyControls();
  else clearBusyControls();
}

const operationRunner = createOperationRunner({
  onBusyChange: setWorkbenchBusy,
  onError: showError,
  onDuplicate: () => showToast("操作进行中，请稍候", { type: "info" }),
});

function run(action, options = {}) {
  return operationRunner.run(async () => {
    showError(null);
    await action();
  }, options);
}

function confirmAction({ title = "确认", message, confirmText = "确定", cancelText = "取消", danger = true, focusConfirm = false }) {
  return new Promise((resolve) => {
    const dialog = $("wb-confirm-dialog");
    if (!dialog) {
      resolve(false);
      return;
    }
    $("wb-confirm-title").textContent = title;
    $("wb-confirm-text").textContent = message;
    const cancel = $("wb-confirm-cancel");
    const ok = $("wb-confirm-ok");
    cancel.textContent = cancelText;
    ok.textContent = confirmText;
    ok.classList.toggle("danger", danger);
    ok.classList.toggle("primary", !danger);
    const cleanup = () => {
      dialog.removeEventListener("close", onClose);
      cancel.removeEventListener("click", onCancel);
      ok.removeEventListener("click", onConfirm);
    };
    const finish = (value) => {
      cleanup();
      resolve(value);
    };
    const onClose = () => finish(false);
    const onCancel = () => closeDialog(dialog);
    const onConfirm = () => {
      cleanup();
      closeDialog(dialog);
      resolve(true);
    };
    dialog.addEventListener("close", onClose);
    cancel.addEventListener("click", onCancel);
    ok.addEventListener("click", onConfirm);
    openDialog(dialog);
    (focusConfirm ? ok : cancel).focus();
  });
}

// 忙碌期间操作控件统一不可用；确认弹框必须保留取消/确认能力。
document.addEventListener(
  "click",
  (event) => {
    if (!operationRunner.busy) return;
    const target =
      event.target instanceof Element
        ? event.target.closest("button, a.wb-btn, .wb-table-row")
        : null;
    if (!target || target.closest("#wb-confirm-dialog")) return;
    event.preventDefault();
    event.stopPropagation();
  },
  true,
);

// 操作进行中重渲染出的按钮也要有禁用外观；只观察新增节点，属性变更不触发自身。
const busyObserver = new MutationObserver(() => {
  if (operationRunner.busy) markBusyControls();
});
busyObserver.observe(document.body, { childList: true, subtree: true });

function selectedProject() {
  return state.projects.find((project) => project.id === state.selected) || null;
}

function syncProjectSettingsShape(event) {
  const headlessInput = $("wb-settings-headless");
  const selfHostedInput = $("wb-settings-self-hosted-ui");
  const fastModeInput = $("wb-settings-fast-mode");
  if (event?.target === headlessInput && headlessInput?.checked) {
    if (selfHostedInput) selfHostedInput.checked = false;
  } else if (event?.target === selfHostedInput && selfHostedInput?.checked) {
    if (headlessInput) headlessInput.checked = false;
  }
  const skipsPrototype = prototypeProjectMode({
    kind: "complex",
    headless: headlessInput?.checked === true,
    self_hosted_ui: selfHostedInput?.checked === true,
    fast_mode: fastModeInput?.checked === true,
  }).skipsPrototype;
  const g2 = $("wb-auto-g2");
  if (!g2) return;
  g2.disabled = skipsPrototype;
  if (skipsPrototype) g2.checked = false;
  $("wb-auto-g2-note").hidden = !skipsPrototype;
}

function fillProjectSettingsDialog(project, settings) {
  $("wb-settings-headless").checked = project.headless === true;
  $("wb-settings-self-hosted-ui").checked = project.self_hosted_ui === true;
  $("wb-settings-fast-mode").checked = project.fast_mode === true;
  $("wb-settings-quality-check").checked = project.skip_review !== true;
  const gates = settings?.gates || {};
  $("wb-auto-g1").checked = gates.G1 === true;
  $("wb-auto-g2").checked = gates.G2 === true;
  $("wb-auto-g4").checked = gates.G4 === true;
  const stages = new Set(
    Array.isArray(settings?.questions?.stages) ? settings.questions.stages : [],
  );
  for (const { id } of AUTO_APPROVAL_STAGES) {
    const input = $(`wb-auto-q-${id}`);
    if (input) input.checked = stages.has(id);
  }
  $("wb-auto-tools").checked = settings?.tools?.auto_approve === true;
  syncProjectSettingsShape();
  $("wb-project-settings-meta").textContent = `${project.id} · 自动审批默认全部关闭`;
}

async function openProjectSettingsDialog() {
  const project = selectedProject();
  if (!project || project.kind !== "complex") return;
  const result = await call("wb_project_auto_approval_get", { project_id: project.id });
  state.projectSettingsProject = project.id;
  fillProjectSettingsDialog(project, result?.auto_approval || {});
  openDialog($("wb-project-settings-dialog"));
}

async function saveProjectSettingsDialog() {
  const projectId = state.projectSettingsProject;
  const project = state.projects.find((row) => row.id === projectId);
  if (!project) {
    throw new Error("项目已变化，请重新打开项目设置");
  }
  const headless = $("wb-settings-headless").checked;
  const selfHostedUi = $("wb-settings-self-hosted-ui").checked;
  const fastMode = $("wb-settings-fast-mode").checked;
  const qualityCheck = $("wb-settings-quality-check").checked;
  const skipReview = !qualityCheck;
  const auto_approval = autoApprovalSettings({
    headless,
    self_hosted_ui: selfHostedUi,
    fast_mode: fastMode,
    gates: {
      G1: $("wb-auto-g1").checked,
      G2: $("wb-auto-g2").checked,
      G4: $("wb-auto-g4").checked,
    },
    stages: AUTO_APPROVAL_STAGES.filter(
      ({ id }) => $(`wb-auto-q-${id}`)?.checked,
    ).map(({ id }) => id),
    tools: {
      auto_approve: $("wb-auto-tools")?.checked === true,
    },
  });
  if (
    headless !== (project.headless === true) ||
    selfHostedUi !== (project.self_hosted_ui === true) ||
    fastMode !== (project.fast_mode === true) ||
    skipReview !== (project.skip_review === true)
  ) {
    await call("wb_project_rename", {
      project_id: projectId,
      title: project.title || project.id,
      headless,
      self_hosted_ui: selfHostedUi,
      skip_review: skipReview,
      fast_mode: fastMode,
    });
    project.headless = headless;
    project.self_hosted_ui = selfHostedUi;
    project.skip_review = skipReview;
    project.fast_mode = fastMode;
  }
  await call("wb_project_auto_approval_set", {
    project_id: projectId,
    auto_approval,
  });
  closeDialog($("wb-project-settings-dialog"));
  state.projectSettingsProject = null;
  await refreshNow();
  showToast("项目设置已保存");
}

function readHashProject() {
  const route = matchWorkbenchPath(location.hash);
  return route?.name === "project" ? route.params.id : null;
}

function writeHashProject(id) {
  if (embedded) return;
  const next = buildWorkbenchPath("project", { id });
  const target = next
    ? new URL(next, location.href).href
    : location.pathname + location.search;
  if (location.href !== target) history.replaceState(null, "", target);
}

let activeTab = requestedTab;
let autoPublishConsumed = false;

async function openReleaseModal() {
  if (!state.selected) return;
  const prepare = await call("wb_release_prepare", { project_id: state.selected });
  renderReleasePrepare(prepare);
}

function syncPrototypeTabForProject(project) {
  const { skipsPrototype } = prototypeProjectMode(project);
  const prototypeTab = $("wb-project-tabs")?.querySelector('[data-wb-tab="prototype"]');
  if (prototypeTab) prototypeTab.hidden = skipsPrototype;
  if (skipsPrototype && activeTab === "prototype") setActiveTab("requirement");
}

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
  const flow = flowRequests.counts();
  const legacyPending = Number(state.decisionCounts?.pending ?? 0);
  const pending = flow.pendingGroups + legacyPending;
  for (const id of ["wb-todo-badge", "wb-flow-todo-badge"]) {
    const badge = $(id);
    if (!badge) continue;
    badge.textContent = String(pending);
    badge.hidden = pending === 0;
  }
  const summary = $("wb-decisions-count");
  if (summary) {
    summary.textContent = `Flow 请求 ${flow.pendingGroups} 组 · 旧流程决策 ${legacyPending} 条`;
  }
}

const decisionHandlers = {
  onSkip(decision) {
    run(async () => {
      await call("wb_decisions_skip", {
        project_id: state.selected,
        id: decision.id,
        source: "human",
        reason: "用户跳过",
      });
      decisionDraftCache.delete(decision.id);
      await loadSelected();
    });
  },
  onResolve(decision, input) {
    run(async () => {
      const answer = decisionAnswer(decision, input);
      await call("wb_decisions_resolve", {
        project_id: state.selected,
        id: decision.id,
        answer,
        source: "human",
      });
      decisionDraftCache.delete(decision.id);
      await loadSelected();
    });
  },
};

function renderProjectList() {
  renderProjects(state.projects, state.selected, { onSelectProject: selectProject });
}

function hideDetailContainers() {
  $("wb-requirement-detail").hidden = true;
  $("wb-ticket-detail").hidden = true;
  $("wb-release-detail").hidden = true;
  renderTicketDetailEmpty();
  renderReleaseDetailEmpty();
}

function beginDetail(detail) {
  state.detailStack = pushDetailStack(state.detailStack, state.detail, detail);
  state.detail = detail;
  state.ticketDetail = null;
}

function openTicketDetail(detail) {
  beginDetail(detail);
  showDetailPage();
  // 列表/需求关联票只有摘要；详情正文按需从 deck 读取。
  run(async () => {
    const fetched = await call("wb_work_item_get", {
      project_id: state.selected,
      ticket_id: detail.id,
      effort: detail.effort || "",
    });
    if (state.detail !== detail) return;
    state.ticketDetail = fetched.ticket || null;
    renderDetailPage();
  });
}

function requirementDetailHandlers(requirement) {
  return {
    onRunAction(action) {
      run(async () => {
        await runRequirementAction(requirement, action);
      });
    },
    onImplement(requirement) {
      run(async () => {
        selectRequirement(requirement.id);
        await implementRequirement(requirement);
      });
    },
    onOpenTicket(ticket) {
      openTicketDetail({
        type: "ticket",
        id: ticket.id,
        effort: requirement.effort || "",
        requirement_id: requirement.id,
        requirement_title: requirement.title || "",
      });
    },
  };
}

function ticketDetailHandlers() {
  return {
    Triage(item) {
      run(async () => {
        await call("wb_work_item_triage", {
          project_id: state.selected,
          ticket_id: item.id,
          effort: item.effort || "",
          ...(item.requirement_id ? { requirement_id: item.requirement_id } : {}),
        });
        await loadSelected();
      });
    },
    Implement(item) {
      run(async () => {
        await call("wb_work_item_implement", {
          project_id: state.selected,
          ticket_id: item.id,
          effort: item.effort || "",
          ...(item.requirement_id ? { requirement_id: item.requirement_id } : {}),
        });
        await loadSelected();
      });
    },
    ViewAttachment(attachment) {
      run(async () => {
        await viewAttachment(attachment);
      });
    },
    AttachmentBlobId(attachment) {
      return attachmentBlobId(attachment);
    },
  };
}

function findDetailTicket() {
  const detail = state.detail;
  if (!detail || detail.type !== "ticket") return null;
  const matches = (row) =>
    row &&
    String(row.id) === String(detail.id) &&
    (!detail.effort || (row.effort || "") === detail.effort);
  return state.tickets.find(matches) || (matches(state.ticketDetail) ? state.ticketDetail : null);
}

function mergedDetailTicket(item) {
  const detail = state.ticketDetail;
  if (
    !detail ||
    String(detail.id) !== String(item.id) ||
    (detail.effort || "") !== (item.effort || "")
  ) {
    return item;
  }
  // 列表行是最新的状态/附件；详情缓存只补列表快照没有的完整正文。
  const merged = { ...detail, ...item };
  const body = detail.description ?? detail.body;
  if (body !== undefined && body !== null) {
    merged.description = body;
    merged.body = body;
  }
  return merged;
}

function renderDetailPage() {
  if (!state.detail) return;
  hideDetailContainers();
  if (state.detail.type === "requirement") {
    const requirement = selectedRequirement();
    if (!requirement) return;
    $("wb-requirement-detail").hidden = false;
    renderRequirementDetail(requirement, requirementDetailHandlers(requirement));
    renderRequirementAttachmentList(requirement);
  } else if (state.detail.type === "ticket") {
    const item = findDetailTicket();
    if (item) renderTicketDetail(mergedDetailTicket(item), ticketDetailHandlers());
    else renderTicketDetailEmpty();
  } else if (state.detail.type === "release") {
    const row = state.releases.find(
      (entry) => String(entry.version || entry.id) === String(state.detail.id),
    );
    if (row) renderReleaseDetail(row, releaseDetailHandlers(row));
    else renderReleaseDetailEmpty();
  }
}

function showDetailPage() {
  $("wb-project-view").hidden = true;
  $("wb-detail-page").hidden = false;
  renderDetailPage();
}

async function backFromDetail() {
  const { parent, stack } = popDetailStack(state.detailStack);
  state.detailStack = stack;
  state.detail = parent;
  state.ticketDetail = null;
  if (!parent) {
    $("wb-detail-page").hidden = true;
    hideDetailContainers();
  }
  await loadSelected();
  if (parent) showDetailPage();
}

function openRequirementDetail(id) {
  state.selectedRequirementId = id;
  state.requirementEditingId = null;
  hideRequirementEditor();
  hideRequirementDeckDetail();
  renderRequirementUi();
  beginDetail({ type: "requirement", id });
  showDetailPage();
}

function selectedRequirement() {
  return state.requirements.find((row) => row.id === state.selectedRequirementId) || null;
}

function selectRequirement(id) {
  state.selectedRequirementId = id;
  state.requirementEditingId = null;
  hideRequirementEditor();
  hideRequirementDeckDetail();
  renderRequirementUi();
}

function editRequirement(requirement) {
  state.selectedRequirementId = requirement.id;
  state.requirementEditingId = requirement.id;
  renderRequirementUi();
  hideRequirementDeckDetail();
  resetPendingFiles("requirement");
  state.requirementExistingAttachments = [...(requirement.attachments || [])];
  state.requirementRemovedAttachments = [];
  renderRequirementEditor({
    editingId: requirement.id,
    requirements: state.requirements,
    requirement,
  });
  renderRequirementExistingAttachments();
}

function startNewRequirement() {
  if (!state.selected) return;
  state.requirementEditingId = null;
  hideRequirementDeckDetail();
  resetPendingFiles("requirement");
  state.requirementExistingAttachments = [];
  state.requirementRemovedAttachments = [];
  renderRequirementEditor({
    editingId: null,
    requirements: state.requirements,
    title: "",
    body: "",
    blockers: [],
  });
  renderRequirementExistingAttachments();
}

async function implementRequirement(requirement) {
  const completion = requirement.status === "completion_check";
  const result = await call(
    completion ? "wb_requirement_completion_start" : "wb_requirements_implement",
    {
      project_id: state.selected,
      requirement_id: requirement.id,
    },
  );
  await loadSelected();
  const meta = $("wb-requirement-detail-meta");
  if (meta) {
    meta.textContent = completion
      ? result.skipped
        ? "已跳过完成核对并关闭 spec"
        : result.started
          ? "已启动完成核对"
          : "完成核对已在运行"
      : `已启动流程 · effort ${result.effort || ""}`;
  }
}

async function deleteRequirement(requirement) {
  const ok = await confirmAction({
    title: "删除需求",
    message: `删除需求“${requirement.title || requirement.id}”？关联 deck 历史不会级联删除。`,
    confirmText: "删除",
  });
  if (!ok) return;
  const payload = {
    project_id: state.selected,
    requirement_id: requirement.id,
  };
  try {
    await call("wb_requirements_delete", payload);
  } catch (error) {
    const detail = errorMessage(error);
    if (!detail.includes("未完成实施票")) throw error;
    const confirmed = await confirmAction({
      title: "关闭关联实施票并删除需求",
      message: `${detail}\n\n是否先关闭这些未完成实施票，再删除需求？deck 历史与已关闭票会保留。`,
      confirmText: "关闭票并删除",
      danger: true,
    });
    if (!confirmed) return;
    await call("wb_requirements_delete", { ...payload, close_tickets: true });
  }
  state.selectedRequirementId = null;
  hideRequirementEditor();
  hideRequirementDeckDetail();
  if (state.detail?.type === "requirement" && String(state.detail.id) === String(requirement.id)) {
    state.detail = null;
    state.detailStack = [];
    state.ticketDetail = null;
    $("wb-detail-page").hidden = true;
    $("wb-project-view").hidden = false;
    hideDetailContainers();
  }
  await loadSelected();
}

async function openRequirementDeck(requirement) {
  const detail = await call("wb_requirements_deck_detail", {
    project_id: state.selected,
    requirement_id: requirement.id,
  });
  renderRequirementDeckDetail(detail);
}

async function runRequirementAction(requirement, action) {
  if (action === "cancel") {
    const ok = await confirmAction({
      title: "取消流程",
      message: `取消需求“${requirement.title || requirement.id}”当前的流程？工作区半成品会保留，关联 agent 任务会停止。`,
      confirmText: "取消流程",
    });
    if (!ok) return;
  }
  const args = {
    project_id: state.selected,
    requirement_id: requirement.id,
    action,
  };
  await call("wb_requirement_run_action", args);
  await loadSelected();
}

function renderRequirementUi() {
  renderRequirementList(state.requirements, state.selectedRequirementId, {
    onSelect(id) {
      openRequirementDetail(id);
    },
    onImplement(requirement) {
      run(async () => {
        selectRequirement(requirement.id);
        await implementRequirement(requirement);
      });
    },
    onEdit(requirement) {
      editRequirement(requirement);
    },
    onDeck(requirement) {
      run(async () => {
        selectRequirement(requirement.id);
        await openRequirementDeck(requirement);
      });
    },
    onDelete(requirement) {
      run(async () => {
        await deleteRequirement(requirement);
      });
    },
  });
  const requirement = selectedRequirement();
  renderRequirementDetail(requirement, requirementDetailHandlers(requirement));
  renderRequirementAttachmentList(requirement);
}

async function attachmentBlobId(attachment) {
  const result = await ui.invokeResult("wb_attachment_get", {
    project_id: state.selected,
    path: attachment.path,
  });
  if (result.isError) throw new Error(result.text || "读取附件失败");
  const blobId = result.structuredContent?.$blob;
  if (typeof blobId !== "string" || !blobId.startsWith("sha256:")) {
    throw new Error(result.text || "附件没有返回 blob");
  }
  return blobId;
}

function renderAttachmentButtons(container, attachments) {
  renderAttachmentList(container, attachments, {
    onOpen: (attachment) => viewAttachment(attachment),
    blobIdFor: attachmentBlobId,
  });
}

function renderRequirementAttachmentList(requirement) {
  const attachments = requirement?.attachments || [];
  renderAttachmentButtons($("wb-requirement-attachments"), attachments);
  const meta = $("wb-requirement-attachments-meta");
  if (meta) {
    meta.textContent = attachments.length ? `${attachments.length} 个附件` : "暂无附件";
  }
}

async function attachRequirementFiles(requirementId, files) {
  if (!state.selected) return;
  for (const file of files) {
    const blob = await ui.uploadBlob(file);
    await call("wb_requirements_attach", {
      project_id: state.selected,
      requirement_id: requirementId,
      name: file.name || "attachment",
      mime: file.type || "application/octet-stream",
      blob: ui.blobArg(blob.id),
    });
  }
}

async function attachWorkItemFiles(item, files) {
  if (!state.selected) return;
  for (const file of files) {
    const blob = await ui.uploadBlob(file);
    await call("wb_work_item_attach", {
      project_id: state.selected,
      ticket_id: item.id,
      effort: item.effort || "",
      ...(item.requirement_id ? { requirement_id: item.requirement_id } : {}),
      name: file.name || "attachment",
      mime: file.type || "application/octet-stream",
      blob: ui.blobArg(blob.id),
    });
  }
}

function readFileAsDataUrl(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ""));
    reader.onerror = () => reject(reader.error || new Error("读取图片预览失败"));
    reader.readAsDataURL(file);
  });
}

function editableAttachmentEntries(rows, kind) {
  return (rows || []).map((row) => {
    const name = row?.name || "附件";
    if (kind === "file") {
      return {
        source: row,
        name,
        image: isImageAttachment({ name, mime: row?.type || "" }),
        load: () => readFileAsDataUrl(row),
      };
    }
    return {
      source: row,
      name,
      image: isImageAttachment(row),
      load: () => attachmentBlobId(row).then((blobId) => `/api/v1/blobs/${blobId}`),
    };
  });
}

function renderEditableAttachmentList(container, entries, onRemove) {
  const rows = Array.isArray(entries) ? entries : [];
  const hasImages = rows.some((entry) => entry.image);
  container.hidden = rows.length === 0;
  container.classList.toggle("has-images", hasImages);
  container.replaceChildren(
    ...rows.map((entry, index) => {
      const item = document.createElement("li");
      item.className = `wb-attachment${entry.image ? " is-image" : ""}`;
      if (entry.image) {
        const frame = document.createElement("span");
        frame.className = "wb-attachment-thumb-frame";
        const image = document.createElement("img");
        image.alt = entry.name;
        image.loading = "lazy";
        frame.append(image);
        item.append(frame);
        Promise.resolve()
          .then(() => entry.load())
          .then((source) => {
            if (item.isConnected) image.src = source;
          })
          .catch(() => {
            if (!item.isConnected) return;
            image.hidden = true;
            frame.classList.add("is-error");
            frame.textContent = "无法读取";
          });
      } else {
        const name = document.createElement("span");
        name.className = "wb-attachment-name";
        name.textContent = entry.name;
        name.title = entry.name;
        item.append(name);
      }
      const remove = document.createElement("button");
      remove.type = "button";
      remove.setAttribute("aria-label", `移除附件 ${entry.name}`);
      remove.title = "移除附件";
      if (entry.image) {
        remove.className = "wb-attachment-remove";
        remove.textContent = "×";
      } else {
        remove.className = "wb-btn";
        remove.textContent = "移除";
      }
      remove.addEventListener("click", () => onRemove(entry, index));
      item.append(remove);
      return item;
    }),
  );
}

function renderRequirementExistingAttachments() {
  const wrap = $("wb-requirement-form-existing");
  const list = $("wb-requirement-form-existing-list");
  const meta = $("wb-requirement-form-existing-meta");
  if (!wrap || !list || !meta) return;
  const attachments = state.requirementExistingAttachments;
  wrap.hidden = attachments.length === 0;
  meta.textContent = attachments.length ? `已有附件 ${attachments.length} 个` : "";
  renderEditableAttachmentList(
    list,
    editableAttachmentEntries(attachments, "saved"),
    (entry, index) => {
      run(async () => {
        const ok = await confirmAction({
          title: "移除附件",
          message: `移除附件“${entry.name}”？保存需求后将从需求中删除该附件；保存前取消编辑不会删除。`,
          confirmText: "移除",
        });
        if (!ok) return;
        state.requirementRemovedAttachments.push(entry.source);
        state.requirementExistingAttachments.splice(index, 1);
        renderRequirementExistingAttachments();
      });
    },
  );
}

function pendingFilesFor(kind) {
  return kind === "requirement" ? state.requirementPendingFiles : state.workItemPendingFiles;
}

function renderPendingFiles(kind) {
  const prefix = kind === "requirement" ? "wb-requirement-form" : "wb-work-item-form";
  const files = pendingFilesFor(kind);
  const list = $(`${prefix}-file-list`);
  const meta = $(`${prefix}-files-meta`);
  if (!list || !meta) return;
  meta.textContent = files.length ? `${files.length} 个文件待上传` : "支持图片或文件，可多选，可粘贴截图";
  renderEditableAttachmentList(
    list,
    editableAttachmentEntries(files, "file"),
    (entry, index) => {
      run(async () => {
        const ok = await confirmAction({
          title: "移除待上传文件",
          message: `从待上传列表移除“${entry.name}”？该文件不会上传。`,
          confirmText: "移除",
        });
        if (!ok) return;
        files.splice(index, 1);
        renderPendingFiles(kind);
      });
    },
  );
}

function addPendingFiles(kind, files) {
  pendingFilesFor(kind).push(...files);
  renderPendingFiles(kind);
}

function resetPendingFiles(kind) {
  if (kind === "requirement") state.requirementPendingFiles = [];
  else state.workItemPendingFiles = [];
  renderPendingFiles(kind);
}

function closeAttachmentPreview() {
  const preview = $("wb-attachment-preview");
  if (preview) preview.hidden = true;
  if (state.attachmentPreviewUrl) {
    URL.revokeObjectURL(state.attachmentPreviewUrl);
    state.attachmentPreviewUrl = null;
  }
}

async function viewAttachment(attachment) {
  if (!state.selected || !attachment?.path) return;
  const blobId = await attachmentBlobId(attachment);
  const response = await fetch(`/api/v1/blobs/${blobId}`, { credentials: "same-origin" });
  if (!response.ok) throw new Error(`读取附件失败：HTTP ${response.status}`);
  const blob = await response.blob();
  closeAttachmentPreview();
  const url = URL.createObjectURL(blob);
  state.attachmentPreviewUrl = url;
  const image = $("wb-attachment-preview-image");
  const mime = attachment.mime || blob.type || "";
  const isImage = isImageAttachment(attachment) || String(mime).startsWith("image/");
  image.hidden = !isImage;
  if (!image.hidden) image.src = url;
  const file = $("wb-attachment-preview-file");
  file.hidden = isImage;
  if (!isImage) {
    const download = $("wb-attachment-preview-download");
    download.href = url;
    download.download = attachment.name || "attachment";
    download.textContent = "下载附件";
    $("wb-attachment-preview-title").textContent = attachment.name || "附件";
  }
  $("wb-attachment-preview").hidden = false;
}

function renderWorkItemList() {
  renderWorkItems(state.tickets, $("wb-work-item-filter").value, {
    onTriage(item) {
      run(async () => {
        await call("wb_work_item_triage", {
          project_id: state.selected,
          ticket_id: item.id,
          effort: item.effort || "",
          ...(item.requirement_id ? { requirement_id: item.requirement_id } : {}),
        });
        await loadSelected();
      });
    },
    onImplement(item) {
      run(async () => {
        await call("wb_work_item_implement", {
          project_id: state.selected,
          ticket_id: item.id,
          effort: item.effort || "",
          ...(item.requirement_id ? { requirement_id: item.requirement_id } : {}),
        });
        await loadSelected();
      });
    },
    onOpenDetail(item) {
      openTicketDetail({ type: "ticket", id: item.id, effort: item.effort || "" });
    },
  });
}

function formatBytes(size) {
  const bytes = Number(size);
  if (!Number.isFinite(bytes) || bytes <= 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

async function downloadReleaseAttachment(row, attachment) {
  if (!state.selected || !attachment?.path) return;
  const result = await ui.invokeResult("wb_release_attachment_get", {
    project_id: state.selected,
    release_id: row.version || row.id,
    path: attachment.path,
  });
  if (result.isError) throw new Error(result.text || "读取发布附件失败");
  const blobId = result.structuredContent?.$blob;
  if (typeof blobId !== "string" || !blobId.startsWith("sha256:")) {
    throw new Error(result.text || "发布附件没有返回 blob");
  }
  const response = await fetch(`/api/v1/blobs/${blobId}`, { credentials: "same-origin" });
  if (!response.ok) throw new Error(`下载发布附件失败：HTTP ${response.status}`);
  const blob = await response.blob();
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = attachment.name || row.version || "release.spk";
  document.body.append(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

async function revealReleaseAttachment(row, attachment) {
  if (!state.selected || !attachment?.path) return;
  await call("wb_release_attachment_reveal", {
    project_id: state.selected,
    release_id: row.version || row.id,
    path: attachment.path,
  });
  showToast("已在资源管理器中定位", { type: "success" });
}

function releaseDetailHandlers(row) {
  return {
    onDownloadAttachment(attachment) {
      run(async () => {
        await downloadReleaseAttachment(row, attachment);
      });
    },
    onRevealAttachment(attachment) {
      run(async () => {
        await revealReleaseAttachment(row, attachment);
      });
    },
  };
}

async function publishPendingRelease(row, button) {
  if (!state.selected || !state.projectWorkspace) return;
  if (button) {
    button.disabled = true;
    button.textContent = "发布中…";
  }
  try {
    const accepted = await call("publish_workspace", {
      workspace: state.projectWorkspace,
      platform: row.platform,
      mode: row.mode || "fat",
      packaging: row.packaging || "standard",
      target: row.target || { kind: "local" },
      project_id: state.selected,
      pending_id: row.id,
    });
    if (!accepted?.task_id) throw new Error("发布任务没有返回 task_id");
    await waitForWorkbenchTask(accepted.task_id, () => {});
    await loadSelected();
    showToast("发布完成，spk 已加入发布记录", { type: "success" });
  } catch (error) {
    await loadSelected().catch(() => {});
    throw error;
  }
}

function releaseStatusBadge(row) {
  const status = row.status || "published";
  const labels = {
    pending: ["待发布", "pending"],
    publishing: ["发布中", "pending"],
    failed: ["发布失败", "danger"],
    published: ["已发布", "done"],
  };
  const [label, tone] = labels[status] || labels.published;
  const badge = document.createElement("span");
  badge.className = `wb-badge ${tone}`;
  badge.textContent = label;
  return badge;
}

function releaseTarget() {
  const kind = $("wb-release-target-kind").value;
  const target = { kind };
  if (kind === "local") {
    const path = $("wb-release-target-path").value.trim();
    if (path) target.path = path;
    return target;
  }
  const repo = $("wb-release-target-repo").value.trim();
  const branch = $("wb-release-target-branch").value.trim();
  if (repo) target.repo = repo;
  if (branch) target.branch = branch;
  target.official = $("wb-release-target-official").checked;
  return target;
}

function syncReleaseTargetFields() {
  const kind = $("wb-release-target-kind").value;
  $("wb-release-target-local").hidden = kind !== "local";
  $("wb-release-target-remote").hidden = kind === "local";
}

function renderReleasePrepare(prepare) {
  state.releasePrepare = prepare;
  const select = $("wb-release-platform");
  select.replaceChildren(
    ...(prepare.platforms || [prepare.default_platform]).map((platform) => {
      const option = document.createElement("option");
      option.value = platform;
      option.textContent = platform;
      return option;
    }),
  );
  select.value = prepare.default_platform;
  const fixed = releaseFixedOptions(prepare);
  $("wb-release-mode").value = fixed.mode;
  $("wb-release-mode").disabled = true;
  $("wb-release-packaging").value = fixed.packaging;
  $("wb-release-packaging").disabled = true;
  const detected = fixed.packaging === "standard" ? "标准 spk" : "复合 spk";
  const pluginDeps = (prepare.plugin_dependencies || []).join("、") || "无";
  const flowDeps = (prepare.flow_dependencies || []).join("、") || "无";
  $("wb-release-packaging-meta").textContent = `复杂项目发布固定：${detected} · 模式 ${fixed.mode}（plugin 依赖：${pluginDeps}；flow 依赖：${flowDeps}）${
    prepare.packaging_reason ? ` · ${prepare.packaging_reason}` : ""
  }`;
  $("wb-release-target-kind").value = "local";
  $("wb-release-target-path").value = "";
  $("wb-release-target-repo").value = "";
  $("wb-release-target-branch").value = "main";
  $("wb-release-target-official").checked = true;
  syncReleaseTargetFields();
  const open = prepare.open_tickets || [];
  $("wb-release-open-wrap").hidden = open.length === 0;
  $("wb-release-open-meta").textContent = open.length
    ? `发布仍会继续，但以下 ${open.length} 项未完成；发布记录会保存当时已完成 ${prepare.completed_count || 0} 项。`
    : `当前没有未完成票据；发布记录会保存已完成 ${prepare.completed_count || 0} 项。`;
  $("wb-release-open-tickets").replaceChildren(
    ...open.map((ticket) => {
      const item = document.createElement("li");
      item.textContent = `#${ticket.id} [${ticket.kind === "bug" ? "缺陷" : "实施票"}] ${ticket.title || ""}`;
      return item;
    }),
  );
  $("wb-release-status").textContent = "";
  openDialog($("wb-release-modal"));
}

async function waitForWorkbenchTask(taskId, onRunning) {
  const deadline = Date.now() + 30 * 60 * 1000;
  for (;;) {
    if (Date.now() > deadline) throw new Error("发布任务超过 30 分钟仍未完成");
    const got = await call("wb_tasks_get", { id: taskId });
    const task = got.task || {};
    if (task.state === "completed") return task.result || {};
    if (task.state === "failed") throw new Error(task.error || "发布失败");
    if (task.state === "interrupted") throw new Error("发布任务被插件重启中断，请重试");
    if (task.state === "cancelled") throw new Error("发布任务已取消");
    if (task.state === "running") onRunning();
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}

function openPrototypeInWebxuiEditor(page) {
  if (!state.selected) return;
  const query = new URLSearchParams({ project: state.selected, page: page.name });
  window.open(`editor/svelte.html?${query.toString()}`, "_blank", "noopener");
}

function renderPrototypePageList() {
  const requirementSelect = $("wb-prototype-requirement");
  const project = selectedProject();
  const { simple, headless, selfHostedUi, hasUnowned, noTargets, hidePrototypeTools } =
    prototypeEntryPolicy(project, state.requirements, state.prototypePages);
  const isRequirement = (id) => state.requirements.some((row) => row.id === id);
  let selectedId = state.prototypeRequirementId;
  if (!isRequirement(selectedId) && selectedId !== "__unassigned__") {
    selectedId = isRequirement(state.selectedRequirementId)
      ? state.selectedRequirementId
      : state.requirements[0]?.id || (hasUnowned ? "__unassigned__" : "");
  } else if (selectedId === "__unassigned__" && !hasUnowned) {
    selectedId = state.requirements[0]?.id || "";
  }
  state.prototypeRequirementId = selectedId || null;
  if (requirementSelect) {
    const options = state.requirements.map((requirement) => {
      const option = document.createElement("option");
      option.value = requirement.id;
      option.textContent = `${requirement.title || requirement.id} · ${
        requirement.prototype_confirmed ? "原型已确认" : "原型未确认"
      }`;
      return option;
    });
    if (hasUnowned) {
      const option = document.createElement("option");
      option.value = "__unassigned__";
      option.textContent = `未归属原型 · ${
        state.prototypePages.filter((page) => !page.requirement_id).length
      }`;
      options.push(option);
    }
    requirementSelect.replaceChildren(...options);
    requirementSelect.value = selectedId;
    requirementSelect.disabled = !state.requirements.length && !hasUnowned;
    requirementSelect.hidden = hidePrototypeTools;
  }
  const requirement = isRequirement(selectedId)
    ? state.requirements.find((row) => row.id === selectedId) || null
    : null;
  const pages =
    selectedId === "__unassigned__"
      ? state.prototypePages.filter((page) => !page.requirement_id)
      : requirement
        ? state.prototypePages.filter((page) => page.requirement_id === requirement.id)
        : [];
  const stageClosed = prototypeReviewClosed(requirement);
  const newButton = $("wb-prototype-page-new");
  if (newButton) {
    newButton.hidden = hidePrototypeTools;
    newButton.disabled = !requirement || stageClosed;
  }
  const goButton = $("wb-prototype-go-requirement");
  if (goButton) goButton.hidden = !noTargets;
  renderPrototypePages(pages, {
    onOpenEditor: openPrototypeInWebxuiEditor,
    onConfirm(page) {
      run(async () => {
        const confirmed = await call("wb_prototype_page_confirm", {
          project_id: state.selected,
          name: page.name,
        });
        await loadSelected();
        showToast(
          confirmed?.g2_confirmed
            ? `页面「${page.title || page.name}」已确认；需求原型已全部确认，G2 自动通过`
            : `页面「${page.title || page.name}」已确认`,
          { type: "success" },
        );
      });
    },
    onEdit(page) {
      state.prototypeEditingName = page.name;
      renderPrototypePageEditor(page, false, {
        requirements: state.requirements,
        requirementId: requirement?.id || state.selectedRequirementId || "",
      });
    },
    onDelete(page) {
      run(async () => {
        await deletePrototypePage(page);
      });
    },
  }, { stageClosed });
  const confirmed = pages.filter((page) => page.confirmed).length;
  $("wb-prototype-pages-meta").textContent = headless
    ? "无页面应用，无需页面"
    : selfHostedUi
      ? "自带 UI，跳过 Svelte 原型/G2"
    : simple
      ? "简单项目不进入原型阶段"
      : noTargets
        ? "还没有需求 · 请先创建需求"
        : selectedId === "__unassigned__"
          ? `共 ${pages.length} 个未归属原型 · 请在编辑页选择所属需求`
          : !requirement
            ? "请先创建需求"
            : !pages.length
              ? `需求「${requirement.title || requirement.id}」还没有原型页面`
              : stageClosed
                ? `共 ${pages.length} 个原型 · 已确认 ${pages.length} · G2 已确认`
                : `共 ${pages.length} 个原型 · 已确认 ${confirmed} · 待确认 ${pages.length - confirmed}`;
  $("wb-prototype-pages-empty").textContent = noTargets
    ? "还没有需求。请先在“需求”页创建需求，再回来添加原型页面。"
    : "还没有原型页面。";
}

async function deletePrototypePage(page) {
  if (!state.selected) return;
  const confirmed = page.confirmed === true;
  const ok = await confirmAction({
    title: confirmed ? "删除已确认页面" : "删除页面",
    message: confirmed
      ? `页面“${page.name}”已确认且项目可能有关联票据/开发，删除后不可恢复。确定删除？`
      : `确定删除页面“${page.title || page.name}”（${page.name}）？删除后不可恢复。`,
    confirmText: "删除",
  });
  if (!ok) return;
  await call("wb_prototype_page_delete", {
    project_id: state.selected,
    name: page.name,
    confirm: confirmed,
  });
  await loadSelected();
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
    const questionTexts = [...item.querySelectorAll(".wb-question")]
      .map((card) => ({
        index: card.dataset.questionIndex,
        value:
          card.querySelector('[data-role="question-free-text"]')?.value || "",
      }))
      .filter((entry) => entry.value);
    drafts.set(id, { checks, free, questionTexts });
  }
  return drafts;
}

const decisionDraftCache = new Map();

function rememberDecisionDrafts() {
  for (const [id, draft] of captureDecisionDrafts()) {
    if (draft.checks.length > 0 || draft.free || draft.questionTexts.length > 0) {
      decisionDraftCache.set(id, draft);
    }
    else decisionDraftCache.delete(id);
  }
  const pendingIds = new Set((state.pendingDecisions || []).map((row) => row.id));
  for (const id of [...decisionDraftCache.keys()]) {
    if (!pendingIds.has(id)) decisionDraftCache.delete(id);
  }
}

function restoreDecisionDrafts() {
  for (const item of $("wb-decisions").querySelectorAll("li[data-decision-id]")) {
    const draft = decisionDraftCache.get(item.dataset.decisionId);
    if (!draft) continue;
    for (const input of item.querySelectorAll('input[type="radio"], input[type="checkbox"]')) {
      if (draft.checks.includes(`${input.name}\u0000${input.value}`)) input.checked = true;
    }
    const free = item.querySelector('[data-role="free-text"]');
    if (free && draft.free) free.value = draft.free;
    for (const card of item.querySelectorAll(".wb-question")) {
      const entry = draft.questionTexts?.find(
        (row) => row.index === card.dataset.questionIndex,
      );
      const input = card.querySelector('[data-role="question-free-text"]');
      if (input && entry?.value) input.value = entry.value;
    }
    item.dispatchEvent(new Event("change", { bubbles: true }));
  }
}

function renderDecisionList({ preserve = false } = {}) {
  if (preserve) rememberDecisionDrafts();
  const rows =
    state.decisionFilter === "history" ? state.historyDecisions : state.pendingDecisions;
  renderDecisions(rows, decisionHandlers, state.decisionFilter, state.decisionCounts);
  for (const button of document.querySelectorAll("[data-decision-filter]")) {
    const active = button.dataset.decisionFilter === state.decisionFilter;
    button.classList.toggle("active", active);
    button.setAttribute("aria-selected", String(active));
  }
  restoreDecisionDrafts();
  updateTodoBadge();
}

function resetDecisionPages() {
  state.historyDecisions = [];
  state.historyOffset = 0;
  state.historyHasMore = false;
  state.historyLoaded = false;
  state.historyLoading = false;
}

async function loadPendingDecisions(project) {
  const listed = await call("wb_decisions_list", {
    project_id: project.id,
    status: "pending",
    order: "asc",
    limit: 200,
  });
  const next = listed.decisions || [];
  state.pendingDecisions = next;
  state.decisionsJson = JSON.stringify(next);
  state.decisionCounts = {
    pending: Number(listed.pending ?? next.length),
    history: Number(listed.history ?? state.decisionCounts.history ?? 0),
  };
  return listed;
}

async function loadHistoryPage(reset = false) {
  const project = selectedProject();
  if (!project || project.kind !== "complex" || state.historyLoading) return;
  if (!reset && !state.historyHasMore) return;
  state.historyLoading = true;
  try {
    const offset = reset ? 0 : state.historyOffset;
    const listed = await call("wb_decisions_list", {
      project_id: project.id,
      history: true,
      order: "desc",
      limit: 20,
      offset,
    });
    const rows = listed.decisions || [];
    state.historyDecisions = reset ? rows : [...state.historyDecisions, ...rows];
    state.historyOffset = offset + rows.length;
    state.historyHasMore = Boolean(listed.has_more);
    state.historyLoaded = true;
    state.decisionCounts = {
      pending: Number(listed.pending ?? state.decisionCounts.pending ?? 0),
      history: Number(listed.history ?? state.decisionCounts.history ?? 0),
    };
    renderDecisionList({ preserve: !reset });
    updateTodoBadge();
  } finally {
    state.historyLoading = false;
  }
}

async function refreshDecisions() {
  const project = selectedProject();
  if (!project || project.kind !== "complex") return;
  const previousHistory = Number(state.decisionCounts?.history ?? 0);
  const listed = await loadPendingDecisions(project);
  const historyChanged = Number(listed.history ?? 0) !== previousHistory;
  if (historyChanged) {
    resetDecisionPages();
    if (state.decisionFilter === "history") {
      await loadHistoryPage(true);
    }
  }
  renderDecisionList({ preserve: true });
  updateTodoBadge();
  const progress = await call("wb_progress_get", { project_id: project.id }).catch(() => null);
  if (progress) state.progress = progress;
}

async function loadSelected() {
  const project = selectedProject();
  $("wb-no-project").hidden = Boolean(project);
  $("wb-project-view").hidden = !project || Boolean(state.detail);
  $("wb-detail-page").hidden = !project || !state.detail;
  if (!project) {
    state.detail = null;
    state.detailStack = [];
    state.ticketDetail = null;
    hideDetailContainers();
    renderProjectList();
    return;
  }
  $("wb-project-title").textContent = project.title || project.id;
  $("wb-project-meta").textContent = `${project.id} · ${project.kind}${
    project.headless
      ? " · 无页面（跳过原型/G2）"
      : project.self_hosted_ui
        ? " · 自带 UI（跳过原型/G2）"
        : ""
  }${project.fast_mode ? " · 极速模式（串行·直接开发）" : ""}${
    project.kind === "complex" && project.skip_review
      ? " · 跳过质量检查"
      : project.kind === "complex"
        ? " · 质量检查"
        : ""
  } · ${project.workspace}`;
  const { complex, simple, skipsPrototype } = prototypeProjectMode(project);
  $("wb-upgrade").hidden = !simple;
  syncPrototypeTabForProject(project);
  $("wb-project-settings").hidden = !complex;
  if (!complex) {
    closeDialog($("wb-project-settings-dialog"));
    state.projectSettingsProject = null;
    state.progress = null;
    state.pendingDecisions = [];
    state.historyDecisions = [];
    state.decisionCounts = { pending: 0, history: 0 };
    resetDecisionPages();
    state.historyProject = project.id;
    state.decisionsJson = "";
    state.tickets = [];
    renderDecisionList();
    updateTodoBadge();
    renderWorkItemList();
    $("wb-work-item-new").disabled = true;
    hideWorkItemForm();
    state.prototypePages = [];
    state.prototypeEditingName = null;
    renderPrototypePageList();
    hidePrototypePageEditor();
    $("wb-prototype-page-new").disabled = true;
    $("wb-prototype-pages-meta").textContent = "简单项目不进入原型阶段";
    $("wb-release-meta").textContent = "简单项目使用 WebXUI 编辑器里的发布入口";
    state.releases = [];
    $("wb-releases").replaceChildren();
    $("wb-releases-empty").hidden = false;
    $("wb-release-open").disabled = true;
    closeDialog($("wb-release-modal"));
    state.requirements = [];
    state.selectedRequirementId = null;
    state.requirementEditingId = null;
    $("wb-requirement-new").disabled = true;
    hideRequirementEditor();
    hideRequirementDeckDetail();
    renderRequirementUi();
    $("wb-requirements-meta").textContent = "简单项目不进入需求/流水线；需要时先升级为复杂项目。";
    renderProjectList();
    return;
  }
  const previousHistoryCount = Number(state.decisionCounts?.history ?? 0);
  const [progress, decisions, tickets, requirements, prototypePageList, releases] =
    await Promise.all([
      call("wb_progress_get", { project_id: project.id }),
      call("wb_decisions_list", {
        project_id: project.id,
        status: "pending",
        order: "asc",
        limit: 200,
      }),
      call("wb_tickets_list", { project_id: project.id }),
      call("wb_requirements_list", { project_id: project.id }).catch(() => ({ requirements: [] })),
      call("wb_prototype_pages_list", { project_id: project.id }).catch(() => ({ pages: [] })),
      call("wb_releases_list", { project_id: project.id }).catch(() => null),
    ]);
  state.progress = progress;
  const nextDecisions = decisions.decisions || [];
  const decisionsJson = JSON.stringify(nextDecisions);
  const decisionsChanged = decisionsJson !== state.decisionsJson;
  const projectChanged = state.historyProject !== project.id;
  const historyCountChanged = Number(decisions.history ?? 0) !== previousHistoryCount;
  state.pendingDecisions = nextDecisions;
  state.decisionsJson = decisionsJson;
  state.decisionCounts = {
    pending: Number(decisions.pending ?? nextDecisions.length),
    history: Number(decisions.history ?? previousHistoryCount),
  };
  if (projectChanged || historyCountChanged) resetDecisionPages();
  state.historyProject = project.id;
  state.tickets = tickets.tickets || [];
  state.requirements = requirements?.requirements || [];
  if (state.selectedRequirementId && !state.requirements.some((row) => row.id === state.selectedRequirementId)) {
    state.selectedRequirementId = null;
  }
  $("wb-requirement-new").disabled = false;
  if (
    state.decisionFilter === "history" &&
    (projectChanged || historyCountChanged || !state.historyLoaded)
  ) {
    await loadHistoryPage(true);
  } else if (decisionsChanged || projectChanged || historyCountChanged) {
    renderDecisionList({ preserve: true });
  }
  $("wb-work-item-new").disabled = false;
  hideWorkItemForm();
  renderWorkItemList();
  renderRequirementUi();
  if (skipsPrototype) {
    state.prototypePages = [];
    state.prototypeEditingName = null;
    $("wb-prototype-page-new").disabled = true;
    hidePrototypePageEditor();
    renderPrototypePageList();
  } else {
    state.prototypePages = prototypePageList?.pages || [];
    state.prototypeEditingName = null;
    $("wb-prototype-page-new").disabled = false;
    hidePrototypePageEditor();
    renderPrototypePageList();
  }
  const releaseRows = Array.isArray(releases?.releases) ? releases.releases : [];
  state.releases = releaseRows;
  state.projectWorkspace = project.workspace;
  const isPendingRow = (row) =>
    row?.pending === true || ["pending", "publishing", "failed"].includes(row?.status);
  const pendingReleaseRows = releaseRows.filter(isPendingRow);
  const publishedReleaseRows = releaseRows.filter((row) => !isPendingRow(row));
  $("wb-release-meta").textContent = publishedReleaseRows.length || pendingReleaseRows.length
    ? `共 ${publishedReleaseRows.length} 个版本${pendingReleaseRows.length ? " · 1 条待发布" : ""}`
    : "";
  $("wb-release-open").disabled = false;
  closeDialog($("wb-release-modal"));
  $("wb-releases-empty").hidden = releaseRows.length > 0;
  const orderedReleaseRows = [...pendingReleaseRows, ...publishedReleaseRows.slice().reverse()];
  $("wb-releases").replaceChildren(
    ...orderedReleaseRows.map((row) => {
      const pending = isPendingRow(row);
      const rowKey = row.version || row.id;
      const item = document.createElement("tr");
      item.className = `wb-table-row${pending ? " wb-release-pending" : ""}`;
      const openDetail = () => {
        beginDetail({ type: "release", id: rowKey });
        showDetailPage();
      };
      item.addEventListener("click", (event) => {
        if (!event.target.closest("button")) openDetail();
      });
      const version = document.createElement("td");
      version.className = "wb-cell-main";
      const versionTitle = document.createElement("button");
      versionTitle.type = "button";
      versionTitle.className = "wb-link";
      versionTitle.textContent = pending
        ? row.version || "待发布"
        : row.version || "?";
      versionTitle.title = pending
        ? `${(row.headCommit || "").slice(0, 12)} · ${(row.commits || []).length} 个提交`
        : row.version || "";
      versionTitle.addEventListener("click", openDetail);
      version.append(versionTitle);
      if (pending && (row.headCommit || row.commits?.length)) {
        const sha = document.createElement("div");
        sha.className = "wb-cell-sub";
        sha.textContent = `${(row.headCommit || "").slice(0, 7)} · ${(row.commits || []).length} 个提交`;
        version.append(sha);
      }
      const published = document.createElement("td");
      published.dataset.label = "发布时间";
      published.textContent = row.publishedAtMs
        ? new Date(row.publishedAtMs).toLocaleString()
        : "—";
      const status = document.createElement("td");
      status.dataset.label = "状态";
      status.append(releaseStatusBadge(row));
      const actions = document.createElement("td");
      actions.className = "wb-col-actions";
      const bar = document.createElement("div");
      bar.className = "wb-table-actions";
      if (pending) {
        const publish = document.createElement("button");
        publish.type = "button";
        publish.className = "wb-btn primary";
        publish.textContent = row.status === "failed" ? "重试发布" : "发布";
        publish.disabled = row.status === "publishing";
        publish.title =
          row.status === "failed" && row.error
            ? `上次发布失败：${row.error}`
            : "按这条待发布记录里的提交构建并发布";
        publish.addEventListener("click", () => {
          run(async () => {
            try {
              await publishPendingRelease(row, publish);
            } catch (error) {
              showToast(errorMessage(error), { type: "error", duration: 3600 });
            }
          });
        });
        bar.append(publish);
      } else {
        bar.append(
          iconButton({
            icon: "info",
            label: `查看发布 ${row.version || ""} 详情`,
            title: "查看发布详情",
            onClick: openDetail,
          }),
        );
      }
      actions.append(bar);
      item.append(version, published, status, actions);
      return item;
    }),
  );
  if (state.detail) {
    $("wb-project-view").hidden = true;
    $("wb-detail-page").hidden = false;
    renderDetailPage();
  } else {
    $("wb-project-view").hidden = false;
    $("wb-detail-page").hidden = true;
  }
  updateTodoBadge();
  renderProjectList();
  if (!autoPublishConsumed && urlParams.get("publish") === "1") {
    autoPublishConsumed = true;
    try {
      await openReleaseModal();
    } catch (error) {
      showError(error);
    }
  }
}

async function selectProject(id) {
  await run(async () => {
    state.selected = id;
    state.detail = null;
    state.detailStack = [];
    state.ticketDetail = null;
    writeHashProject(id);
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
  await Promise.all([loadSelected(), refreshFlowRequests()]);
}

async function refreshFlowRequests() {
  flowRequests.setMode(state.decisionFilter);
  await flowRequests.refreshAll({ silent: true, force: true });
}

async function refresh(options = {}) {
  await run(async () => {
    await refreshNow();
  }, options);
}

$("wb-refresh").addEventListener("click", () => refresh());
$("wb-create-form").addEventListener("submit", (event) => {
  event.preventDefault();
  run(async () => {
    const args = projectCreateArgs({
      workspace: $("wb-workspace").value,
      title: $("wb-title").value,
      kind: $("wb-kind").value,
      frontend: $("wb-frontend").value,
      backend: $("wb-backend").value,
      headless: $("wb-headless").checked,
    });
    const created = await call("wb_project_create", args);
    $("wb-create-form").reset();
    state.selected = created.project.id;
    writeHashProject(state.selected);
    await refreshNow();
  });
});

async function loadProjectTemplates() {
  const frontendSelect = $("wb-frontend");
  const backendSelect = $("wb-backend");
  if (!frontendSelect || !backendSelect) return;
  try {
    const catalog = await call("wb_project_templates");
    const defaults = catalog?.defaults || {};
    for (const [key, select] of [
      ["frontend", frontendSelect],
      ["backend", backendSelect],
    ]) {
      const templates = Array.isArray(catalog?.[`${key}s`]) ? catalog[`${key}s`] : [];
      if (templates.length === 0) throw new Error("没有可用的 WebXUI 前端或后端模板");
      const defaultId =
        defaults[key] || templates.find((template) => template.default)?.id || templates[0].id;
      select.replaceChildren();
      for (const template of templates) {
        const option = document.createElement("option");
        option.value = template.id;
        option.textContent = template.label || template.id;
        if (template.id === defaultId) {
          option.selected = true;
          option.defaultSelected = true;
        }
        select.append(option);
      }
      select.value = defaultId;
    }
  } catch (error) {
    showError(error);
  }
}
$("wb-upgrade").addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    const ok = await confirmAction({
      title: "升级为复杂项目",
      message: "升级为复杂项目会新增 .workbench 与 .scratch 目录，已有页面/表/文件保留。继续？",
      confirmText: "升级",
      danger: false,
      focusConfirm: true,
    });
    if (!ok) return;
    await call("wb_project_upgrade", { project_id: state.selected });
    await refreshNow();
  }),
);
$("wb-project-settings").addEventListener("click", () =>
  run(async () => {
    await openProjectSettingsDialog();
  }),
);
$("wb-settings-headless")?.addEventListener("change", syncProjectSettingsShape);
$("wb-settings-self-hosted-ui")?.addEventListener("change", syncProjectSettingsShape);
$("wb-settings-fast-mode")?.addEventListener("change", syncProjectSettingsShape);
$("wb-cancel-project-settings").addEventListener("click", () => {
  state.projectSettingsProject = null;
  closeDialog($("wb-project-settings-dialog"));
});
$("wb-save-project-settings").addEventListener("click", () =>
  run(async () => {
    await saveProjectSettingsDialog();
  }),
);
$("wb-prototype-go-requirement").addEventListener("click", () => {
  setActiveTab("requirement");
  run(async () => {
    startNewRequirement();
  });
});
$("wb-requirement-new").addEventListener("click", () =>
  run(async () => {
    startNewRequirement();
  }),
);
$("wb-cancel-requirement").addEventListener("click", () => {
  state.requirementEditingId = null;
  resetPendingFiles("requirement");
  state.requirementExistingAttachments = [];
  state.requirementRemovedAttachments = [];
  renderRequirementExistingAttachments();
  hideRequirementEditor();
});
$("wb-save-requirement").addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    const body = $("wb-requirement-body").value.trim();
    if (!body) throw new Error("需求正文不能为空");
    const args = {
      project_id: state.selected,
      title: $("wb-requirement-title").value.trim(),
      body,
      blocked_by: selectedBlockers(),
    };
    const editingId = state.requirementEditingId;
    const files = [...state.requirementPendingFiles];
    const removedAttachments = editingId ? [...state.requirementRemovedAttachments] : [];
    const saved = editingId
      ? await call("wb_requirements_update", {
          ...args,
          requirement_id: editingId,
        })
      : await call("wb_requirements_create", args);
    const requirementId = saved.requirement?.id || editingId || state.selectedRequirementId;
    state.requirementEditingId = null;
    state.selectedRequirementId = requirementId;
    state.requirementExistingAttachments = [];
    state.requirementRemovedAttachments = [];
    hideRequirementEditor();
    resetPendingFiles("requirement");
    renderRequirementExistingAttachments();
    if (requirementId && removedAttachments.length > 0) {
      for (const attachment of removedAttachments) {
        await call("wb_requirements_attachment_remove", {
          project_id: state.selected,
          requirement_id: requirementId,
          path: attachment.path,
        });
      }
    }
    if (requirementId && files.length > 0) {
      await attachRequirementFiles(requirementId, files);
    }
    await loadSelected();
  }),
);
$("wb-requirement-form-attach").addEventListener("click", () =>
  $("wb-requirement-form-files").click(),
);
$("wb-requirement-form-files").addEventListener("change", (event) => {
  const files = Array.from(event.target.files ?? []);
  event.target.value = "";
  addPendingFiles("requirement", files);
});
$("wb-detail-back").addEventListener("click", () =>
  run(async () => {
    await backFromDetail();
  }),
);
$("wb-requirement-detail-deck").addEventListener("click", () =>
  run(async () => {
    const requirement = selectedRequirement();
    if (requirement) await openRequirementDeck(requirement);
  }),
);
$("wb-attachment-preview-close").addEventListener("click", closeAttachmentPreview);
$("wb-attachment-preview").addEventListener("click", (event) => {
  if (event.target === event.currentTarget) closeAttachmentPreview();
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && !$("wb-attachment-preview")?.hidden) closeAttachmentPreview();
});
$("wb-release-open").addEventListener("click", () =>
  run(async () => {
    await openReleaseModal();
  }),
);
$("wb-release-cancel").addEventListener("click", () => {
  closeDialog($("wb-release-modal"));
  state.releasePrepare = null;
});
$("wb-release-target-kind").addEventListener("change", syncReleaseTargetFields);
$("wb-release-run").addEventListener("click", () =>
  run(async () => {
    if (!state.selected || !state.releasePrepare) return;
    const status = $("wb-release-status");
    const button = $("wb-release-run");
    button.disabled = true;
    try {
      status.textContent = "正在提交发布任务…";
      const target = releaseTarget();
      const accepted = await call("publish_workspace", {
        workspace: state.releasePrepare.workspace,
        platform: $("wb-release-platform").value,
        mode: $("wb-release-mode").value,
        packaging: $("wb-release-packaging").value,
        project_id: state.releasePrepare.project_id || state.selected,
        target,
      });
      if (!accepted?.task_id) throw new Error("发布任务没有返回 task_id");
      status.textContent = "正在构建并发布当前工作区快照…";
      await waitForWorkbenchTask(accepted.task_id, () => {
        status.textContent = "正在构建并发布当前工作区快照…";
      });
      closeDialog($("wb-release-modal"));
      state.releasePrepare = null;
      await loadSelected();
      if ($("wb-release-meta")) $("wb-release-meta").textContent = "手动发布完成";
    } catch (error) {
      status.textContent = errorMessage(error);
    } finally {
      button.disabled = false;
    }
  }),
);
$("wb-work-item-filter").addEventListener("change", renderWorkItemList);
$("wb-work-item-new").addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    resetPendingFiles("workItem");
    renderWorkItemForm(state.requirements);
  }),
);
$("wb-cancel-work-item").addEventListener("click", () => {
  resetPendingFiles("workItem");
  hideWorkItemForm();
});
$("wb-save-work-item").addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    const args = readWorkItemForm();
    const files = [...state.workItemPendingFiles];
    const created = await call("wb_work_item_create", { project_id: state.selected, ...args });
    const createdKey = created.created?.key || created.created?.id;
    hideWorkItemForm();
    resetPendingFiles("workItem");
    if (createdKey && files.length > 0) {
      await attachWorkItemFiles(
        {
          id: createdKey,
          effort: created.effort || "",
          requirement_id: created.requirement_id || "",
        },
        files,
      );
    }
    await loadSelected();
  }),
);
$("wb-work-item-form-attach").addEventListener("click", () =>
  $("wb-work-item-form-files").click(),
);
$("wb-work-item-form-files").addEventListener("change", (event) => {
  const files = Array.from(event.target.files ?? []);
  event.target.value = "";
  addPendingFiles("workItem", files);
});
// 从 WebXUI 编辑器标签页切回工作台时重新拉一次数据，避免原型页面列表/编辑弹框
// 继续使用打开编辑器前的旧 snapshot。表单弹框打开期间不刷新，避免打断输入。
let lastReturnRefresh = 0;
async function refreshOnReturn() {
  if (document.hidden) return;
  if (document.querySelector("dialog[open]")) return;
  const now = Date.now();
  if (now - lastReturnRefresh < 500) return;
  lastReturnRefresh = now;
  void flowRequests.refreshAll({ silent: true });
  if (!state.selected) return;
  await run(async () => {
    await loadSelected();
  }, { background: true });
}
window.addEventListener("focus", () => void refreshOnReturn());
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) void refreshOnReturn();
});

window.addEventListener("hashchange", () => {
  const fromHash = readHashProject();
  if (fromHash && fromHash !== state.selected) {
    run(async () => {
      state.selected = fromHash;
      await loadSelected();
    }, { background: true });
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
        await flowRequests.refreshAll({ silent: true });
      }, { background: true });
    } else {
      await refresh({ background: true });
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
  if (button.dataset.wbTab === "release" && state.selected) {
    run(async () => {
      await loadSelected();
    }, { background: true });
  }
});
$("wb-prototype-requirement")?.addEventListener("change", (event) => {
  state.prototypeRequirementId = event.target.value || null;
  renderPrototypePageList();
});
$("wb-prototype-page-new").addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    const requirement = state.requirements.find(
      (row) => row.id === state.prototypeRequirementId,
    );
    if (!requirement) {
      showToast("请先选择需求，再新增原型页面", { type: "info" });
      return;
    }
    state.prototypeEditingName = null;
    renderPrototypePageEditor(null, true, {
      requirements: state.requirements,
      requirementId: requirement.id,
    });
  }),
);
$("wb-cancel-prototype-page").addEventListener("click", () => {
  state.prototypeEditingName = null;
  hidePrototypePageEditor();
});
$("wb-save-prototype-page").addEventListener("click", () =>
  run(async () => {
    if (!state.selected) return;
    const page = readPrototypePageForm();
    await call("wb_prototype_page_save", {
      project_id: state.selected,
      page,
      requirement_id: page.requirement_id || undefined,
      ...(state.prototypeEditingName ? { original_name: state.prototypeEditingName } : {}),
    });
    if (page.requirement_id) state.prototypeRequirementId = page.requirement_id;
    state.prototypeEditingName = null;
    await loadSelected();
  }),
);
$("wb-flow-requests-refresh")?.addEventListener("click", () => {
  run(async () => {
    await flowRequests.refreshAll({ silent: true, force: true });
  }, { background: true });
});
$("wb-flow-requests-more")?.addEventListener("click", () => {
  run(async () => {
    await flowRequests.loadMoreHistory();
  });
});
function setTodoDrawer(open) {
  const drawer = $("wb-todo-drawer");
  if (!drawer) return;
  drawer.hidden = !open;
  for (const id of ["wb-todo-toggle", "wb-flow-todo-open"]) {
    $(id)?.setAttribute("aria-expanded", String(open));
  }
  if (open) {
    flowRequests.setMode(state.decisionFilter);
    void flowRequests.refreshAll({ silent: true });
  }
}
$("wb-todo-toggle")?.addEventListener("click", () => {
  setTodoDrawer($("wb-todo-drawer")?.hidden !== false);
});
$("wb-flow-todo-open")?.addEventListener("click", () => {
  setTodoDrawer($("wb-todo-drawer")?.hidden !== false);
});
for (const button of document.querySelectorAll("[data-decision-filter]")) {
  button.addEventListener("click", () => {
    state.decisionFilter = button.dataset.decisionFilter;
    renderDecisionList({ preserve: true });
    flowRequests.setMode(state.decisionFilter);
    if (state.decisionFilter === "history") {
      run(async () => {
        if (!state.historyLoaded) await loadHistoryPage(true);
        await flowRequests.refreshHistory({ silent: true });
      });
    } else {
      run(async () => {
        await flowRequests.refreshPending({ silent: true });
      });
    }
  });
}
const todoDrawer = $("wb-todo-drawer");
todoDrawer?.addEventListener("scroll", () => {
  if (
    state.decisionFilter !== "history" ||
    state.historyLoading ||
    !state.historyHasMore
  ) {
    return;
  }
  if (todoDrawer.scrollTop + todoDrawer.clientHeight >= todoDrawer.scrollHeight - 96) {
    run(async () => {
      await loadHistoryPage(false);
    });
  }
});
$("wb-todo-close")?.addEventListener("click", () => {
  setTodoDrawer(false);
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && !$("wb-todo-drawer")?.hidden) {
    setTodoDrawer(false);
  }
});

function pastedFiles(event) {
  const clipboard = event.clipboardData;
  if (!clipboard) return [];
  const files = [];
  for (const item of clipboard.items ?? []) {
    if (item.kind !== "file") continue;
    const raw = item.getAsFile();
    if (!raw) continue;
    if (raw.name) {
      files.push(raw);
      continue;
    }
    const extensions = {
      "image/png": ".png",
      "image/jpeg": ".jpg",
      "image/webp": ".webp",
      "image/gif": ".gif",
    };
    const extension = extensions[raw.type] || ".png";
    files.push(
      new File([raw], `screenshot-${Date.now()}${extension}`, {
        type: raw.type || "image/png",
      }),
    );
  }
  if (files.length === 0 && clipboard.files?.length) {
    files.push(...clipboard.files);
  }
  return files;
}

document.addEventListener("paste", (event) => {
  const files = pastedFiles(event);
  if (files.length === 0) return;
  const requirementEditor = $("wb-requirement-editor");
  if (requirementEditor?.hasAttribute("open")) {
    event.preventDefault();
    addPendingFiles("requirement", files);
    return;
  }
  const workItemEditor = $("wb-work-item-editor");
  if (workItemEditor?.hasAttribute("open")) {
    event.preventDefault();
    addPendingFiles("workItem", files);
    return;
  }
  if ($("wb-attachment-preview") && !$("wb-attachment-preview").hidden) return;
  // 详情页只读附件；附件在创建/编辑弹框里添加。
});

let flowPollTimer = null;
async function pollFlowRequests() {
  flowPollTimer = null;
  if (!document.hidden) {
    await flowRequests.refreshPending({ silent: true });
    if (state.decisionFilter === "history" && flowRequests.state.historyLoaded) {
      await flowRequests.refreshHistory({ silent: true });
    }
  }
  scheduleFlowPoll();
}
function scheduleFlowPoll() {
  if (flowPollTimer) return;
  const failed = Boolean(flowRequests.state.pendingError || flowRequests.state.historyError);
  const delay = failed ? 30000 : flowRequests.hasPending() ? 5000 : 15000;
  flowPollTimer = setTimeout(pollFlowRequests, delay);
}

setActiveTab(activeTab);
syncSystemTheme();
loadProjectTemplates();
refresh();
if (urlParams.get("todo") === "1") setTodoDrawer(true);
scheduleFlowPoll();
document.documentElement.dataset.workbenchReady = "1";
