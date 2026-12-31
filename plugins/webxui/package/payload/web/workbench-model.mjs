// 交付工作台 UI 的纯逻辑（票 09）：只做表单/投影/校验，不碰 DOM 与网络。
// Node 可直接 import 做单测；浏览器里由 workbench.js 引用。

export const STAGE_LABELS = {
  requirement: '需求与规格',
  prototype: '原型设计',
  development: '开发',
  release: '发布',
  released: '已发布',
};

export const GATE_LABELS = {
  G1: '拆解确认',
  G2: '原型确认',
  G3: '开发完成',
  G4: '发布确认',
};

export const STATUS_LABELS = {
  pending: '待决定',
  resolved: '已决定',
  cancelled: '已取消',
  skipped: '已跳过',
};

export const TICKET_STATUS_LABELS = {
  todo: '待办',
  doing: '进行中',
  blocked: '阻塞',
  done: '完成',
};

/** 票据状态徽标色调：待实施 warning（琥珀）、实施中蓝色、阻塞红、完成绿。 */
export function ticketStatusTone(status) {
  if (status === 'done') return 'done';
  if (status === 'blocked') return 'danger';
  if (status === 'todo') return 'warning';
  return 'pending';
}

export const REQUIREMENT_ATTACHMENT_MAX_FILES = 8;
export const REQUIREMENT_IMAGE_MAX_BYTES = 8 * 1024 * 1024;
export const REQUIREMENT_ATTACHMENT_MAX_BYTES = 20 * 1024 * 1024;

/** requirement 工件 content 兼容旧文本与新 `{text, attachments}` 对象。 */
export function parseRequirementContent(content) {
  if (typeof content === 'string') return { text: content, attachments: [] };
  if (content && typeof content === 'object' && !Array.isArray(content)) {
    return {
      text: typeof content.text === 'string' ? content.text : '',
      attachments: Array.isArray(content.attachments) ? content.attachments : [],
    };
  }
  return { text: '', attachments: [] };
}

/** 保存时没有附件就保持纯文本，有附件才写 `{text, attachments}`。 */
export function requirementContentForSave(text, attachments) {
  const rows = Array.isArray(attachments) ? attachments : [];
  return rows.length > 0 ? { text: String(text ?? ''), attachments: rows } : String(text ?? '');
}

/** 前端先校验附件数量/大小；服务端仍会再校验一次。 */
export function validateRequirementFiles(existingCount, files) {
  const incoming = Array.from(files ?? []);
  const existing = Number.isFinite(Number(existingCount)) ? Math.max(0, Number(existingCount)) : 0;
  if (existing + incoming.length > REQUIREMENT_ATTACHMENT_MAX_FILES) {
    return { ok: false, error: `最多添加 ${REQUIREMENT_ATTACHMENT_MAX_FILES} 个附件` };
  }
  for (const file of incoming) {
    const name = String(file?.name || '附件');
    const size = Number(file?.size || 0);
    if (!Number.isFinite(size) || size <= 0) {
      return { ok: false, error: `附件为空或大小无效：${name}` };
    }
    const image = String(file?.type || '').toLowerCase().startsWith('image/');
    const limit = image ? REQUIREMENT_IMAGE_MAX_BYTES : REQUIREMENT_ATTACHMENT_MAX_BYTES;
    if (size > limit) {
      return {
        ok: false,
        error: `${image ? '图片' : '附件'}过大（最大 ${limit / 1024 / 1024}MB）：${name}`,
      };
    }
  }
  return { ok: true };
}

function asText(value) {
  return typeof value === 'string' ? value.trim() : '';
}

/**
 * 创建项目表单 → wb_project_create 参数；校验失败抛 Error。
 * 质量检查（内部字段 skip_review，界面取反）与极速模式（fast_mode）统一在创建后的项目设置中修改，不随创建请求发送。
 */
export function projectCreateArgs(form) {
  const workspace = asText(form?.workspace);
  if (!workspace) throw new Error('工作区路径不能为空');
  if (!/^([A-Za-z]:[\\/]|\/)/.test(workspace)) {
    throw new Error('工作区必须是绝对路径');
  }
  const kind = form?.kind === 'complex' ? 'complex' : 'simple';
  const title = asText(form?.title) || '未命名项目';
  const args = { workspace, title, kind };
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

/** 手动添加 Decision 表单 → wb_decisions_open 参数。 */
export function decisionOpenArgs(projectId, form) {
  const question = asText(form?.question);
  if (!question) throw new Error('问题不能为空');
  const rawOptions = asText(form?.options)
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);
  const options = rawOptions.map((line, index) => {
    const [id, ...rest] = line.split('|');
    if (rest.length > 0 && asText(id)) {
      return { id: asText(id), label: asText(rest.join('|')) };
    }
    return { id: `opt${index + 1}`, label: line };
  });
  const args = {
    project_id: projectId,
    question,
    options,
    allow_free_text: Boolean(form?.allowFreeText),
    resolver: { kind: 'human', auto: false },
    source: 'manual',
  };
  if (options.length === 0 && !args.allow_free_text) {
    throw new Error('至少需要一个选项，或允许自由文本');
  }
  return args;
}

/** 待办回答控件 → wb_decisions_resolve 的 answer（与后端同样校验）。 */
export function decisionAnswer(decision, input) {
  if (!decision || decision.status !== 'pending') {
    throw new Error('这个待办不是待决定状态');
  }
  const questions = Array.isArray(decision.questions) ? decision.questions : [];
  if (questions.length > 0) {
    const submitted = Array.isArray(input?.answers) ? input.answers : [];
    if (submitted.length !== questions.length) {
      throw new Error('请一次回答全部问题');
    }
    const answers = questions.map((question, index) => {
      const item =
        submitted.find((answer) => answer?.key === question.key) || submitted[index];
      const selected = Array.isArray(item?.selected)
        ? [...new Set(item.selected.map((value) => String(value)).filter(Boolean))]
        : [];
      const freeText = asText(item?.freeText ?? item?.free_text);
      const optionIds = new Set((question.options || []).map((option) => option.id));
      if (!selected.length && !freeText) {
        throw new Error(`请回答：${question.title || question.key}`);
      }
      if (!question.multiple && selected.length > 1) {
        throw new Error(`单选题只能选择一个答案：${question.title || question.key}`);
      }
      if (freeText.length > 4000) throw new Error("自由填写最多 4000 个字符");
      if (selected.some((value) => !optionIds.has(value))) {
        throw new Error('选项不存在');
      }
      const answer = { key: question.key, selected };
      if (freeText) answer.free_text = freeText;
      return answer;
    });
    return { answers };
  }
  const optionId = asText(input?.optionId);
  const freeText = asText(input?.freeText);
  if (optionId) {
    const option = (decision.options || []).find(
      (row) => row.id === optionId || row.label === optionId,
    );
    if (!option) throw new Error('选项不存在');
    if (freeText && !decision.allow_free_text) {
      throw new Error('该待办不允许自由文本');
    }
    const answer = { value: option.id, label: option.label };
    if (freeText) answer.free_text = freeText;
    return answer;
  }
  if (!freeText) throw new Error('请选择一个选项或填写自由文本');
  if (!decision.allow_free_text) throw new Error('该待办不允许自由文本');
  return { value: freeText, free_text: freeText };
}

/** 把进度投影成 UI 行（阶段顺序固定，缺字段时降级为空）。 */
export function progressRows(progress) {
  const stages = progress?.stages || [];
  return stages.map((stage) => ({
    id: stage.id,
    label: STAGE_LABELS[stage.id] || stage.id,
    done: Boolean(stage.done),
  }));
}

export function gateRows(progress) {
  const gates = progress?.gates || {};
  return ['G1', 'G2', 'G3', 'G4'].map((id) => ({
    id,
    label: GATE_LABELS[id],
    done: Boolean(gates[id]),
  }));
}

/** 票据列表行：未完成阻塞项展示出来，UI 不自行发明 ready 规则。 */
export function ticketRows(tickets) {
  return (tickets || []).map((ticket) => {
    const blockers = Array.isArray(ticket.blocked_by) ? ticket.blocked_by : [];
    return {
      id: ticket.id,
      title: ticket.title || ticket.id,
      status: ticket.status || 'todo',
      statusLabel: TICKET_STATUS_LABELS[ticket.status] || ticket.status || 'todo',
      blockers,
      ready: Boolean(ticket.ready),
    };
  });
}

/** 服务端错误 → 一行可读文本（含 stale_revision/阻塞等业务提示）。 */
export function errorMessage(error) {
  if (!error) return '未知错误';
  const text = typeof error === 'string' ? error : error.message || String(error);
  return text.replace(/^Error:\s*/, '') || '未知错误';
}

export function nextStageLabel(progress) {
  return STAGE_LABELS[progress?.current_stage] || progress?.current_stage || '未知';
}

/** 已解决 question 的勾选态：优先 answer.answers，兼容旧单题 answer.value/values。 */
export function selectedQuestionOptions(decision, question) {
  const answers = decision?.answer?.answers;
  if (Array.isArray(answers)) {
    const row = answers.find(
      (answer) =>
        answer &&
        (answer.key === question?.key ||
          (question?.interaction_id && answer.interaction_id === question.interaction_id)),
    );
    return Array.isArray(row?.selected) ? row.selected.map((value) => String(value)) : [];
  }
  const questions = Array.isArray(decision?.questions) ? decision.questions : [];
  if (questions.length !== 1) return [];
  if (Array.isArray(decision?.answer?.values)) {
    return decision.answer.values.map((value) => String(value));
  }
  return typeof decision?.answer?.value === 'string' ? [decision.answer.value] : [];
}

/** 已解决 question 的自由填写：优先 answer.answers 对应题，兼容旧单题顶层字段。 */
export function selectedQuestionFreeText(decision, question) {
  const answers = decision?.answer?.answers;
  if (Array.isArray(answers)) {
    const row = answers.find(
      (answer) =>
        answer &&
        (answer.key === question?.key ||
          (question?.interaction_id && answer.interaction_id === question.interaction_id)),
    );
    const text = row?.free_text ?? row?.freeText;
    return typeof text === 'string' ? text : "";
  }
  const questions = Array.isArray(decision?.questions) ? decision.questions : [];
  if (questions.length !== 1) return "";
  const text = decision?.answer?.free_text ?? decision?.answer?.freeText;
  return typeof text === 'string' ? text : "";
}

/** 本地时间统一显示到秒；悬停 title 用同一完整本地时间。 */
export function formatLocalTimestamp(ms) {
  const value = Number(ms);
  if (!Number.isFinite(value) || value <= 0) return '';
  const date = new Date(value);
  const pad = (part) => String(part).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

/** 待办历史时间：创建时间固定；处理时间取 resolution.at_ms，其次最后一条 history/updated_at_ms。 */
export function decisionTimes(decision) {
  const created = Number(decision?.created_at_ms) || 0;
  if (!created) return { created: 0, processed: 0 };
  if (decision?.status === 'pending') return { created, processed: 0 };
  const history = Array.isArray(decision?.history) ? decision.history : [];
  const processed =
    Number(decision?.resolution?.at_ms) ||
    Number(history[history.length - 1]?.at_ms) ||
    Number(decision?.updated_at_ms) ||
    0;
  return { created, processed };
}

/** 历史答案摘要：多题/自由文本/选项标签，用于展开面板的“答案”字段。 */
export function decisionAnswerSummary(decision) {
  const answer = decision?.answer || {};
  const free = answer.free_text ?? answer.freeText;
  if (Array.isArray(answer.answers)) {
    const questions = Array.isArray(decision?.questions) ? decision.questions : [];
    const rows = answer.answers.map((item, index) => {
      const question = questions.find((row) => row?.key === item?.key) || questions[index];
      const selected = Array.isArray(item?.selected)
        ? item.selected.map((value) => String(value))
        : [];
      const labels = selected.map(
        (id) => (question?.options || []).find((option) => option.id === id)?.label || id,
      );
      const title = question?.title || question?.key || `Q${index + 1}`;
      const freeText = asText(item?.free_text ?? item?.freeText);
      return `${title}：${labels.join('、') || '（未选择）'}${freeText ? `（自由填写：${freeText}）` : ''}`;
    });
    const hasQuestionFreeText = answer.answers.some((item) =>
      Boolean(asText(item?.free_text ?? item?.freeText)),
    );
    if (free && !hasQuestionFreeText) rows.push(`自由文本：${free}`);
    return rows.join('；');
  }
  const value = answer.value ?? answer.optionId ?? answer.label;
  const options = Array.isArray(decision.options) ? decision.options : [];
  const label = options.find((option) => option?.id === value)?.label || value;
  return [typeof label === 'string' ? label : '', free ? `自由文本：${free}` : '']
    .filter(Boolean)
    .join('；');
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

/** 审批类历史 Decision 的状态文案：resolved + approve/deny 明确显示批准/拒绝。 */
export function decisionStatusLabel(decision) {
  if (decision?.source !== "agent.approval" || decision?.status !== "resolved") return null;
  const raw = String(decision?.answer?.value ?? decision?.answer?.label ?? "").trim().toLowerCase();
  if (["approve", "approved", "批准", "允许"].includes(raw)) return { text: "已批准", variant: "done" };
  if (["deny", "denied", "reject", "拒绝"].includes(raw)) return { text: "已拒绝", variant: "danger" };
  return null;
}

const LEGACY_FAILURE_QUESTION =
  /^票据\s+.+?\s*失败\s*[：:]\s*如何处理\s*[？?]\s*原因\s*[：:]([\s\S]*)$/;
const FAILURE_QUESTION_PREFIX = /^票据\s+.+?\s*失败\s*[：:]/;

/** 失败恢复 Decision 的展示标题：旧数据把原因拼在 question 里，这里只取问题部分。 */
export function decisionQuestionTitle(decision) {
  const question = typeof decision?.question === "string" ? decision.question.trim() : "";
  if (!question || decision?.source !== "agent.failure") return question;
  if (LEGACY_FAILURE_QUESTION.test(question)) {
    const marker = question.search(/\s*原因\s*[：:]/);
    return marker > 0 ? question.slice(0, marker).trim() : question;
  }
  if (FAILURE_QUESTION_PREFIX.test(question)) return question;
  const ticket = String(decision?.links?.ticket_id ?? "").trim();
  return ticket ? `票据 ${ticket} 失败：如何处理？` : "失败恢复：如何处理？";
}

/** 失败恢复 Decision 的详情原因：优先 question_reason，旧数据回退到 question 后缀。 */
export function decisionFailureReason(decision) {
  if (decision?.source !== "agent.failure") return "";
  const explicit =
    typeof decision?.question_reason === "string" ? decision.question_reason.trim() : "";
  if (explicit) return explicit;
  const question = typeof decision?.question === "string" ? decision.question.trim() : "";
  const match = question.match(LEGACY_FAILURE_QUESTION);
  return match?.[1]?.trim() || "";
}

/** 需求最后一面确认后自动形成需求级 G2；保留 G2 状态供开发阶段展示。 */
export function prototypeReviewClosed(requirement) {
  return requirement?.prototype_confirmed === true;
}

/** 需求仍有失败票据待处理时的提示文案；无 pending failure Decision 时为空。 */
export function requirementPendingFailureNote(requirement) {
  const pending = requirement?.pending_failure_decision;
  if (!pending || typeof pending !== "object") return "";
  const ticket = pending.ticket_id ? ` #${pending.ticket_id} ` : "";
  return `有失败票据${ticket}待处理，请先在待办中处理恢复方式`;
}

/** 复杂项目发布弹框固定选项：模式固定 fat；打包形态按检测结果（无依赖=标准 spk）。 */
export function releaseFixedOptions(prepare) {
  return {
    mode: "fat",
    packaging: prepare?.packaging === "composite" ? "composite" : "standard",
  };
}

/** 项目自动审批 question 阶段；对话框与保存载荷共用这一顺序。 */
export const AUTO_APPROVAL_STAGES = [
  { id: "requirement", label: "需求阶段" },
  { id: "prototype", label: "原型阶段" },
  { id: "spec", label: "规格阶段" },
  { id: "development", label: "开发阶段" },
  { id: "complete", label: "完成阶段" },
];

/** 自动审批表单 → wb_project_auto_approval_set 的 auto_approval 载荷。 */
export function autoApprovalSettings(input) {
  const gates = input?.gates || {};
  const selected = new Set(Array.isArray(input?.stages) ? input.stages : []);
  const headless = input?.headless === true;
  const selfHostedUi = input?.self_hosted_ui === true;
  const fastMode = input?.fast_mode === true;
  return {
    version: 1,
    gates: {
      G1: gates.G1 === true,
      G2:
        !skipsPrototypeFlags({
          headless,
          self_hosted_ui: selfHostedUi,
          fast_mode: fastMode,
        }) && gates.G2 === true,
      G4: gates.G4 === true,
    },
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

/** 重试按钮在 pending failure Decision 存在时必须禁用，避免绕过 Decision 另起 run。 */
export function requirementRetryDisabled(requirement, active) {
  return (
    requirement?.blocked === true ||
    active === true ||
    requirement?.status === "completed" ||
    Boolean(requirement?.pending_failure_decision)
  );
}

/** 需求详情“继续/重新启动流程”按钮状态：失败/停止后给出明显入口，复用 implement 从合适阶段续跑。 */
export function requirementRetryControl(requirement) {
  const active = requirement?.flow_active === true;
  const visible = requirement?.status !== "completed" && !active;
  const disabled = requirementRetryDisabled(requirement, active);
  const completion = requirement?.status === "completion_check";
  const label =
    completion
      ? "完成核对"
      : requirement?.status === "stopped_failed"
        ? "重新启动流程"
        : "继续/重新启动流程";
  let title = label;
  if (requirement?.blocked === true) {
    title = "被前置需求阻塞，暂无实施";
  } else if (requirement?.pending_failure_decision) {
    title = requirementPendingFailureNote(requirement);
  } else if (completion) {
    title = "启动完成核对：核对 spec 与实现证据；通过关闭 spec，发现缺口/缺陷则建票并回到开发";
  } else if (requirement?.status === "stopped_failed") {
    title = "流程失败，重新启动（已有规格/票据时从开发阶段续跑）";
  } else if (!disabled) {
    title = "继续/重新启动流程（已有规格/票据时从开发阶段续跑）";
  }
  return { visible, disabled, label, title };
}

const FLOW_RUN_STATUS_LABELS = {
  queued: "排队中",
  running: "运行中",
  paused: "已暂停",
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
  const base = FLOW_RUN_STATUS_LABELS[run.status] || run.status || "";
  if (run.status === "paused" && run.pause_reason) {
    return `${base}（${FLOW_PAUSE_REASON_LABELS[run.pause_reason] || run.pause_reason}）`;
  }
  return base;
}

export function flowStepStateLabel(state) {
  return FLOW_STEP_STATE_LABELS[state] || state || "";
}

/** 暂停/等待时给用户的操作提示；gate/wait 明确去待办或等待区，不提供继续。 */
export function flowRunPauseHint(run) {
  if (!run || run.status !== "paused") return "";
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

/** 按 run 状态给出可执行操作；gate/wait 不提供继续，terminal 无操作。 */
export function flowRunActions(run) {
  if (!run) return [];
  const actions = [];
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
  if (["queued", "running", "paused"].includes(run.status)) {
    actions.push({
      id: "cancel",
      label: "取消",
      title: "取消流程；工作区半成品保留，关联 agent 任务停止",
      danger: true,
    });
  }
  return actions;
}
