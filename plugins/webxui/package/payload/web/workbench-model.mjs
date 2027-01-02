// 交付工作台 UI 的纯逻辑：只做表单/投影/校验，不碰 DOM 与网络。
// Node 可直接 import 做单测；浏览器里由 workbench.js 引用。

/** 票据状态徽标色调：待实施 warning（琥珀）、实施中蓝色、阻塞红、完成绿。 */
export function ticketStatusTone(status) {
  if (status === 'done') return 'done';
  if (status === 'blocked') return 'danger';
  if (status === 'todo') return 'warning';
  return 'pending';
}

function asText(value) {
  return typeof value === 'string' ? value.trim() : '';
}

/**
 * 创建项目表单 → wb_project_create 参数；校验失败抛 Error。
 * 极速模式（fast_mode）统一在创建后的项目设置中修改，不随创建请求发送。
 */
export function projectCreateArgs(form) {
  const workspace = asText(form?.workspace);
  if (workspace && !/^([A-Za-z]:[\\/]|\/)/.test(workspace)) {
    throw new Error('工作区必须是绝对路径');
  }
  const kind = form?.kind === 'complex' ? 'complex' : 'simple';
  const title = asText(form?.title) || '未命名项目';
  const args = { title, kind };
  if (workspace) args.workspace = workspace;
  const frontend = asText(form?.frontend);
  const backend = asText(form?.backend);
  if (frontend) args.frontend = frontend;
  if (backend) args.backend = backend;
  if (kind === 'complex' && form?.headless === true) args.headless = true;
  return args;
}

function skipsPrototypeFlags(flags) {
  return (
    flags?.headless === true ||
    flags?.self_hosted_ui === true ||
    flags?.fast_mode === true
  );
}

/** 项目维度上的原型入口模式：headless、自带 UI 与极速模式都跳过 WebXUI 管理的 Svelte 原型。 */
export function prototypeProjectMode(project) {
  const complex = project?.kind === 'complex';
  const headless = complex && project.headless === true;
  const selfHostedUi = complex && project.self_hosted_ui === true;
  const fastMode = complex && project.fast_mode === true;
  return {
    complex,
    simple: project?.kind === 'simple',
    headless,
    selfHostedUi,
    fastMode,
    skipsPrototype: complex && skipsPrototypeFlags(project),
  };
}

/** 原型页展示策略：DOM 只应用布尔结果，页签切换与原型面板共用同一判断。 */
export function prototypeEntryPolicy(project, requirements, pages) {
  const mode = prototypeProjectMode(project);
  const requirementRows = Array.isArray(requirements) ? requirements : [];
  const pageRows = Array.isArray(pages) ? pages : [];
  const hasUnowned = pageRows.some((page) => !page.requirement_id);
  const noTargets =
    mode.complex &&
    !mode.skipsPrototype &&
    requirementRows.length === 0 &&
    !hasUnowned;
  return {
    ...mode,
    hasUnowned,
    noTargets,
    hidePrototypeTab: mode.skipsPrototype,
    hidePrototypeTools: mode.skipsPrototype || mode.simple || noTargets,
  };
}

/** 导入的 .wxui 若创建了 complex 项目（例如 headless 归档），界面应进入 complex 视图。 */
export function importedProjectSelection(id, complexes) {
  return Array.isArray(complexes) && complexes.some((project) => project?.id === id)
    ? 'complex'
    : 'project';
}

/** 服务端错误 → 一行可读文本（含 stale_revision/阻塞等业务提示）。 */
export function errorMessage(error) {
  if (!error) return '未知错误';
  const text = typeof error === 'string' ? error : error.message || String(error);
  return text.replace(/^Error:\s*/, '') || '未知错误';
}

/** 本地时间统一显示到秒；悬停 title 用同一完整本地时间。 */
export function formatLocalTimestamp(ms) {
  const value = Number(ms);
  if (!Number.isFinite(value) || value <= 0) return '';
  const date = new Date(value);
  const pad = (part) => String(part).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

/** 评论时间：有 atMs/at_ms 显示本地到秒，否则空（UI 显示时间未知）。 */
export function commentTimestamp(comment) {
  const value = Number(comment?.atMs ?? comment?.at_ms);
  return Number.isFinite(value) && value > 0 ? formatLocalTimestamp(value) : '';
}

/** 完成类评论：deck verified 或 workbench verification。 */
export function isCompletionComment(comment) {
  const body = String(comment?.body ?? '').trim();
  if (!body) return false;
  return (
    /(?:^|\n)\s*verified\b/i.test(body) ||
    /(?:^|\n)\s*workbench verification\b/i.test(body) ||
    /workbench verification:/i.test(body)
  );
}

/** 复杂项目发布弹框固定选项：模式固定 fat；打包形态按检测结果（无依赖=标准 spk）。 */
export function releaseFixedOptions(prepare) {
  return {
    mode: "fat",
    packaging: prepare?.packaging === "composite" ? "composite" : "standard",
  };
}

/** 项目自动审批 question 阶段；与 delivery flow 的 managed_turn stage 同名。 */
export const AUTO_APPROVAL_STAGES = [
  { id: "requirement", label: "需求阶段" },
  { id: "prototype", label: "原型阶段" },
  { id: "tickets", label: "拆票阶段" },
  { id: "development", label: "开发阶段" },
  { id: "quality", label: "质量阶段" },
];

/** 自动审批表单 → wb_project_auto_approval_set 的 auto_approval 载荷。 */
export function autoApprovalSettings(input) {
  const selected = new Set(Array.isArray(input?.stages) ? input.stages : []);
  return {
    version: 2,
    questions: {
      stages: AUTO_APPROVAL_STAGES.filter(({ id }) => selected.has(id)).map(({ id }) => id),
      mode: "recommended",
    },
    tools: {
      auto_approve: input?.tools?.auto_approve === true,
    },
  };
}

/** 详情来源栈：比较两个详情是否同一目标（票据按 id+effort）。 */
export function sameDetail(detail, other) {
  if (!detail || !other || detail.type !== other.type) return false;
  if (String(detail.id) !== String(other.id)) return false;
  if (detail.type === "ticket") {
    return (detail.effort || "") === (other.effort || "");
  }
  return true;
}

/** 打开新详情前的栈更新：无当前详情清栈；同详情不重复压栈；否则压入当前详情。 */
export function pushDetailStack(stack, current, next) {
  const rows = Array.isArray(stack) ? [...stack] : [];
  if (!current) return [];
  if (sameDetail(current, next)) return rows;
  return [...rows, current];
}

/** 返回上一详情：弹出栈顶；栈空返回 null。 */
export function popDetailStack(stack) {
  const rows = Array.isArray(stack) ? [...stack] : [];
  const parent = rows.pop() ?? null;
  return { parent, stack: rows };
}

/** 启动/重试按钮门槛：被阻塞、运行中或已完成时禁用。 */
export function requirementRetryDisabled(requirement, active = requirement?.flow_active === true) {
  return (
    requirement?.blocked === true ||
    active === true ||
    requirement?.status === "completed"
  );
}

/** 需求详情“启动/重新启动全链路流程”按钮状态。 */
export function requirementRetryControl(requirement) {
  const active = requirement?.flow_active === true;
  const visible = requirement?.status !== "completed" && !active;
  const disabled = requirementRetryDisabled(requirement, active);
  const failed = requirement?.flow_error?.status === "failed";
  const failedNode = String(requirement?.flow_run?.failed_node || "");
  const retryNode = String(requirement?.flow_run?.retry_node || failedNode);
  const retry = failed && retryNode.length > 0;
  const label =
    requirement?.status === "stopped_failed"
      ? retry
        ? "继续全链路流程"
        : "重新启动全链路流程"
      : requirement?.status === "pending"
        ? "启动全链路流程"
        : "继续全链路流程";
  let title = label;
  if (requirement?.blocked === true) {
    title = "被前置需求阻塞，暂无启动";
  } else if (retry) {
    title = `从 ${retryNode} 阶段继续当前流程；已完成阶段不重跑`;
  } else if (requirement?.status === "stopped_failed") {
    title =
      requirement?.flow_error?.status === "cancelled"
        ? "流程已取消，重新从需求开始全链路流程"
        : "流程失败且无法定位失败节点，重新从需求开始全链路流程";
  } else if (requirement?.status === "pending") {
    title = "启动从需求确认到发布的全链路流程";
  } else if (!disabled) {
    title = "继续运行全链路流程";
  }
  return { visible, disabled, label, title, retry, retryNode };
}

const FLOW_RUN_STATUS_LABELS = {
  queued: "排队中",
  running: "运行中",
  paused: "已暂停",
  parked: "等待中",
  succeeded: "已完成",
  failed: "已失败",
  cancelled: "已取消",
};

const FLOW_PAUSE_REASON_LABELS = {
  gate: "等待人工确认",
  wait_input: "等待输入",
  wait: "等待信号",
  manual: "手动暂停",
  journal_limit: "日志达到上限",
  interrupted: "执行中断",
};

const FLOW_STEP_STATE_LABELS = {
  pending: "待开始",
  active: "进行中",
  waiting: "等待中",
  done: "已完成",
  failed: "失败",
  skipped: "已跳过",
  cancelled: "已取消",
};

export function flowRunStatusLabel(run) {
  if (!run) return "";
  if (run.recovering === true) return "恢复执行中";
  const base = FLOW_RUN_STATUS_LABELS[run.status] || run.status || "";
  if (run.status === "paused" && run.pause_reason) {
    return `${base}（${FLOW_PAUSE_REASON_LABELS[run.pause_reason] || run.pause_reason}）`;
  }
  return base;
}

export function flowStepStateLabel(state) {
  return FLOW_STEP_STATE_LABELS[state] || state || "";
}

/** 暂停/等待时给用户的操作提示；活动等待去待办处理 Flow 请求。 */
export function flowRunPauseHint(run) {
  if (!run) return "";
  if (run.recovering === true) {
    return "任务未完成，正在按当前进度重试未完成步骤；恢复不会追加新的用户输入";
  }
  if (run.status === "parked") {
    return "流程在活动节点等待 Agent 回合或到待办处理 Flow 请求";
  }
  if (run.status !== "paused") return "";
  switch (run.pause_reason) {
    case "gate":
      return "等待人工确认，请到待办处理";
    case "wait_input":
      return "等待输入，请到待办处理";
    case "wait":
      return "等待信号或等待区提交";
    case "manual":
      return "手动暂停，可继续或取消";
    case "journal_limit":
      return "日志达到上限，可压缩并继续";
    case "interrupted":
      return "执行中断，需要人工恢复；当前可取消";
    default:
      return "";
  }
}

/** 开发步骤显示关联 ticket 的完成数/总数；其它步骤只显示名称。 */
export function flowRunStepText(step, requirement) {
  let text = step?.label || "";
  if (step?.id === "development") {
    const tickets = Array.isArray(requirement?.related_tickets)
      ? requirement.related_tickets
      : [];
    if (tickets.length > 0) {
      const done = tickets.filter((ticket) => !ticket?.open).length;
      text += `（${done}/${tickets.length}）`;
    }
  }
  return text;
}

/** 按 run 状态给出可执行操作；人工门/等待通过 Flow 请求处理，不提供继续。 */
export function flowRunActions(run) {
  if (!run) return [];
  // 恢复态来自 failed/cancelled run 的托管会话在跑；真实 run 不是 active，
  // 不能对它调用 pause/cancel/retry。
  if (run.recovering === true) return [];
  const actions = [];
  const retryNode = String(run.retry_node || run.failed_node || "");
  if (run.status === "failed" && retryNode) {
    actions.push({
      id: "retry",
      label:
        run.retry_node && run.retry_node !== run.failed_node
          ? "继续未完成阶段"
          : "重试失败节点",
      title: `从 ${retryNode} 阶段继续当前流程；已完成阶段不重跑`,
    });
  }
  if (run.status === "running") {
    actions.push({
      id: "pause",
      label: "暂停",
      title: "暂停后不再派发新节点，已派发的调用会正常收尾",
    });
  }
  if (
    run.status === "paused" &&
    (run.pause_reason === "manual" || run.pause_reason === "journal_limit")
  ) {
    actions.push({
      id: "continue",
      label: run.pause_reason === "journal_limit" ? "压缩并继续" : "继续",
      title: run.pause_reason === "journal_limit" ? "压缩日志并继续运行" : "继续运行流程",
    });
  }
  if (["queued", "running", "paused", "parked"].includes(run.status)) {
    actions.push({
      id: "cancel",
      label: "取消",
      title: "取消流程；工作区半成品保留，活动中的 Agent 回合由 flow 取消",
      danger: true,
    });
  }
  return actions;
}

/** 归一化工作区路径，用于把 Agent 会话/工作树 workspace 匹配回 complex 项目。 */
export function normalizeWorkspacePath(value) {
  let text = String(value ?? "").trim();
  if (text.startsWith("\\\\?\\")) text = text.slice(4);
  text = text.replace(/\\+/g, "/").replace(/\/+/g, "/");
  if (text.length > 1) text = text.replace(/\/+$/, "");
  return text.toLowerCase();
}

/** 找到包含 workspace 的最具体 complex 项目（主工作区或 `.worktrees/**` 子目录）。 */
export function matchWorkspaceProject(projects, workspace) {
  const target = normalizeWorkspacePath(workspace);
  if (!target) return null;
  let best = null;
  let bestLength = -1;
  for (const project of Array.isArray(projects) ? projects : []) {
    const root = normalizeWorkspacePath(project?.workspace);
    if (!root) continue;
    if (target !== root && !target.startsWith(`${root}/`)) continue;
    if (root.length > bestLength) {
      best = project;
      bestLength = root.length;
    }
  }
  return best;
}

/** 待办专用视图关闭时返回的 WebXUI 首页地址（保留 workspace 作为打开项目的上下文）。 */
export function workbenchHomeUrl(locationHref, workspace = "") {
  const home = new URL("index.html", locationHref);
  const value = typeof workspace === "string" ? workspace.trim() : "";
  if (value) home.searchParams.set("workspace", value);
  return home.toString();
}
