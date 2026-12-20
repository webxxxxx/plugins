// Deck 面板的纯逻辑：提示词模板、分组、阻塞解析与摘要。无 DOM 依赖，可单测。

export function normalizeTheme(theme) {
  return theme === 'dark' ? 'dark' : 'light';
}

export function workspaceArgs(workspace) {
  return workspace ? { workspace: String(workspace) } : {};
}

export function normalizeLocalPath(value) {
  let text = String(value ?? '').trim();
  if (!text) return '';
  text = text.replace(/[\\/]+$/, '');
  if (/^[A-Za-z]:$/.test(text)) return `${text}\\`;
  return text || '/';
}

export function isAbsoluteLocalPath(value) {
  const text = String(value ?? '').trim();
  return /^[A-Za-z]:[\\/]/.test(text) || text.startsWith('\\\\') || text.startsWith('/');
}

export function splitTrackerPath(value) {
  const path = normalizeLocalPath(value);
  if (!path) return null;
  const match = /^(.*)[\\/]([^\\/]+)$/.exec(path);
  if (!match) return null;
  let parent = match[1];
  if (!parent && path.startsWith('/')) parent = '/';
  if (/^[A-Za-z]:$/.test(parent)) parent = `${parent}\\`;
  if (!parent) return null;
  return { parent, name: match[2], path };
}

export function joinLocalPath(base, relative) {
  const child = String(relative ?? '').trim();
  if (!child) return normalizeLocalPath(base);
  if (isAbsoluteLocalPath(child)) return normalizeLocalPath(child);
  const root = normalizeLocalPath(base);
  if (!root) return child;
  return `${root}/${child.replace(/\\/g, '/').replace(/^\/+/, '')}`;
}

export function locationArgs(location) {
  return {
    ...workspaceArgs(location?.workspace),
    trackerRoot: typeof location?.trackerRoot === 'string' ? location.trackerRoot : '',
  };
}

export function statusLabel(issue) {
  const status = issue?.status;
  if (typeof status === 'string' && status.trim()) return status.trim();
  return issue?.isOpen === false ? 'closed' : 'open';
}

export function ticketGroupOf(issue, tickets = []) {
  if (issue?.isOpen === false) return 'closed';
  if (issueBlockedByOpen(issue, tickets)) return 'blocked';
  const status = String(issue?.status ?? '').trim().toLowerCase();
  if (['claimed', 'in-progress', 'in_progress', 'doing', 'working', 'active'].includes(status)) {
    return 'claimed';
  }
  return 'takeable';
}

export function ticketCounts(issues = [], tickets = issues) {
  const counts = { takeable: 0, claimed: 0, blocked: 0, closed: 0, total: 0 };
  for (const issue of issues ?? []) {
    counts[ticketGroupOf(issue, tickets)] += 1;
    counts.total += 1;
  }
  return counts;
}

const LABEL_TONES = {
  bug: 'red',
  'kind:bug': 'red',
  'type:bug': 'red',
  'needs-triage': 'amber',
  triage: 'amber',
  'ready-for-agent': 'green',
  ready: 'green',
  'wayfinder:task': 'green',
  enhancement: 'cyan',
  feature: 'cyan',
  'wayfinder:map': 'purple',
  map: 'purple',
  'wayfinder:grilling': 'purple',
  discussion: 'purple',
  'wayfinder:research': 'blue',
  research: 'blue',
  'wayfinder:prototype': 'orange',
  prototype: 'orange',
  spec: 'blue',
};
const LABEL_PALETTE = ['blue', 'purple', 'cyan', 'green', 'amber', 'red', 'gray'];

export function labelTone(label) {
  const normalized = String(label ?? '').trim().toLowerCase();
  if (!normalized) return 'gray';
  if (LABEL_TONES[normalized]) return LABEL_TONES[normalized];
  let hash = 0;
  for (const char of normalized) hash = (hash * 31 + char.codePointAt(0)) >>> 0;
  return LABEL_PALETTE[hash % LABEL_PALETTE.length];
}

export function ticketLabels(issues = []) {
  const labels = new Set();
  for (const issue of issues ?? []) {
    for (const label of issue?.labels ?? []) {
      if (label) labels.add(String(label));
    }
  }
  return [...labels].sort((left, right) => left.localeCompare(right));
}

export function parentTicketOf(issue, items = []) {
  if (!issue || issue.mapItem) return null;
  const raw = typeof issue.partOf === 'string' ? issue.partOf.trim() : '';
  const key = raw.replace(/^#/, '').replace(/\.md$/, '');
  const issues = (items ?? []).filter((item) => !item.mapItem);
  const issueParent = key
    ? issues.find(
        (item) =>
          String(item.number) === key ||
          item.slug === key ||
          item.id === key ||
          item.id === raw ||
          item.path === raw,
      )
    : null;
  if (issueParent) {
    return {
      number:
        issueParent.number != null ? String(issueParent.number) : issueParent.slug || issueParent.id,
      title: issueParent.title || issueParent.slug || issueParent.id,
      kind: 'issue',
      id: issueParent.id,
    };
  }
  const maps = (items ?? []).filter((item) => item.mapItem);
  const mapParent =
    (key
      ? maps.find(
          (item) =>
            item.effort === key || item.slug === key || item.id === key || item.path === raw,
        )
      : null) ?? maps.find((item) => item.effort === issue.effort);
  if (mapParent) {
    return {
      number: mapParent.effort || mapParent.slug || mapParent.id,
      title: mapParent.title || mapParent.effort || mapParent.slug,
      kind: 'map',
      id: mapParent.id,
    };
  }
  return null;
}

export function filterAndSortTickets(
  issues = [],
  { tickets = issues, group = 'all', label = '', sort = 'number' } = {},
) {
  const filtered = (issues ?? []).filter((issue) => {
    const labels = Array.isArray(issue?.labels) ? issue.labels : [];
    if (group === 'open') {
      if (issue?.isOpen === false) return false;
    } else if (group === 'triage') {
      if (issue?.isOpen === false) return false;
      if (labels.length > 0 && !labels.includes('needs-triage')) return false;
    } else if (group !== 'all' && ticketGroupOf(issue, tickets) !== group) {
      return false;
    }
    if (label && !labels.includes(label)) return false;
    return true;
  });
  const byNumber = (left, right) =>
    (left.number ?? Number.MAX_SAFE_INTEGER) - (right.number ?? Number.MAX_SAFE_INTEGER) ||
    String(left.path ?? '').localeCompare(String(right.path ?? ''));
  filtered.sort((left, right) => {
    const leftMap = left.mapItem ? 1 : 0;
    const rightMap = right.mapItem ? 1 : 0;
    if (leftMap !== rightMap) return rightMap - leftMap;
    if (sort === 'title') {
      return (
        String(left.title ?? '').localeCompare(String(right.title ?? ''), 'zh-CN') ||
        byNumber(left, right)
      );
    }
    if (sort === 'updated' || sort === 'created') {
      const leftTime = Number(left.updatedAt ?? 0);
      const rightTime = Number(right.updatedAt ?? 0);
      if (leftTime !== rightTime) {
        return sort === 'updated' ? rightTime - leftTime : leftTime - rightTime;
      }
      return byNumber(left, right);
    }
    if (sort === 'status') {
      return (
        statusLabel(left).localeCompare(statusLabel(right), 'zh-CN') || byNumber(left, right)
      );
    }
    return byNumber(left, right);
  });
  return filtered;
}

export function unifiedListItems(snapshot = {}) {
  const items = [];
  for (const effort of snapshot?.efforts ?? []) {
    const map = effort?.map;
    const spec = effort?.spec;
    const container = map ?? spec;
    const containerKind = map ? 'map' : spec ? 'spec' : null;
    const issues = Array.isArray(effort?.issues) ? effort.issues : [];
    if (container) {
      const labels = [
        ...new Set([...(Array.isArray(container.labels) ? container.labels : []), 'wayfinder:map']),
      ];
      const status = typeof container.status === 'string' ? container.status.trim() : '';
      const closed = ['closed', 'done', 'resolved', 'completed'].includes(
        status.toLowerCase(),
      );
      const updatedAt = issues.reduce(
        (latest, issue) => Math.max(latest, Number(issue?.updatedAt ?? 0)),
        0,
      );
      items.push({
        id: `effort:${effort.slug}`,
        path: container.path || effort.path,
        effort: effort.slug,
        number: null,
        slug: effort.slug,
        title: container.title || effort.title || effort.slug,
        status: status || 'active',
        isOpen: !closed,
        type: containerKind,
        containerKind,
        labels,
        blockedBy: [],
        blockedByIds: [],
        commentsCount: 0,
        updatedAt,
        mapItem: true,
      });
    }
    for (const issue of issues) {
      items.push({ ...issue, mapItem: false });
    }
  }
  return items;
}

export function currentRouteItem(workRoute = null) {
  const group = Array.isArray(workRoute?.groups)
    ? workRoute.groups.find((item) => item.currentSession) ?? null
    : null;
  const routeItems = Array.isArray(group?.items) ? group.items : [];
  return routeItems.reduce((latest, item) => {
    if (!latest) return item;
    return Number(item?.actionAt ?? 0) >= Number(latest?.actionAt ?? 0) ? item : latest;
  }, null);
}

export function parseDocumentSections(body) {
  const lines = String(body ?? '').split(/\r?\n/);
  const sections = [];
  const preamble = [];
  let current = null;
  for (const line of lines) {
    const heading = /^##\s+(.+?)\s*$/.exec(line);
    if (heading) {
      if (current && current.content.join('\n').trim()) {
        sections.push({ title: current.title, content: current.content.join('\n').trim() });
      } else if (current === null && preamble.join('\n').trim()) {
        sections.push({ title: '', content: preamble.join('\n').trim() });
      }
      current = { title: heading[1].trim(), content: [] };
      continue;
    }
    if (current) current.content.push(line);
    else preamble.push(line);
  }
  if (current && current.content.join('\n').trim()) {
    sections.push({ title: current.title, content: current.content.join('\n').trim() });
  } else if (current === null && preamble.join('\n').trim()) {
    sections.push({ title: '', content: preamble.join('\n').trim() });
  }
  return sections;
}

export function canComment(snapshot) {
  return Boolean(snapshot?.writable && snapshot?.capabilities?.comments);
}

export function resolveBlockers(issue, tickets = []) {
  const byId = new Map((tickets ?? []).map((ticket) => [ticket.id, ticket]));
  const ids = Array.isArray(issue?.blockedByIds) ? issue.blockedByIds : [];
  return ids.map((id) => {
    const target = byId.get(id);
    return {
      id,
      title: target?.title ?? id,
      isOpen: target?.isOpen ?? null,
    };
  });
}

export function issueBlockedByOpen(issue, tickets = []) {
  return resolveBlockers(issue, tickets).some((blocker) => blocker.isOpen === true);
}

function clip(text, limit = 1600) {
  const value = String(text ?? '').trim();
  if (value.length <= limit) return value;
  return `${value.slice(0, limit)}…`;
}

function promptPath(base, path) {
  if (!path) return '';
  return base ? joinLocalPath(base, path) : path;
}

export function issuePrompt(issue, mode = 'start', workspace = '') {
  const action = mode === 'continue' ? '继续' : '开始';
  const lines = [
    `请${action}处理 Deck 任务：${issue?.title ?? '未命名任务'}`,
    `路径：${promptPath(workspace, issue?.path ?? issue?.id ?? '')}`,
    `状态：${statusLabel(issue)}`,
  ];
  const labels = Array.isArray(issue?.labels) ? issue.labels : [];
  if (labels.length) lines.push(`标签：${labels.join('、')}`);
  const blockers = Array.isArray(issue?.blockedBy) ? issue.blockedBy : [];
  if (blockers.length) lines.push(`阻塞引用：${blockers.join('、')}`);
  lines.push(
    '',
    '请先阅读该任务所在 effort 的 map.md / spec.md（若存在）与任务正文，再按任务要求执行；完成后请更新任务文件状态并在需要时补充说明。',
  );
  const body = clip(issue?.body);
  if (body) lines.push('', '任务正文：', body);
  return lines.join('\n');
}

export function mapPrompt(effort, view, mode = 'continue', workspace = '') {
  const action = mode === 'start' ? '开始' : '继续';
  const title = view?.title || effort;
  const lines = [
    `请${action} Deck 地图工作：${title}`,
    `Effort：${effort}`,
    `地图：${view?.map?.path ? promptPath(workspace, view.map.path) : '（无 map.md）'}`,
    `规格：${view?.spec?.path ? promptPath(workspace, view.spec.path) : '（无 spec.md）'}`,
  ];
  const open = (view?.tickets ?? []).filter((ticket) => ticket.isOpen !== false);
  if (open.length) {
    lines.push('', '未完成任务：');
    for (const ticket of open) {
      lines.push(
        `- #${ticket.number ?? '?'} ${ticket.title}（${promptPath(workspace, ticket.path)}）`,
      );
    }
  }
  lines.push('', '请先读取上述地图与规格，选择最合适的未完成任务并在 Agent 中开始或继续。');
  return lines.join('\n');
}

export function fixatePrompt() {
  return '请把当前会话已经确认的结论沉淀为 Markdown 文档，并同步更新相关任务票与地图。';
}

export function handoffPrompt() {
  return '请把当前会话整理成交接文档，包含目标、已完成、未完成事项与下一步，并保存到 .scratch/handoff/。';
}

export function summaryCounts(snapshot = {}) {
  const efforts = Array.isArray(snapshot?.efforts) ? snapshot.efforts : [];
  let takeable = 0;
  let bug = 0;
  let triage = 0;
  for (const effort of efforts) {
    const issues = Array.isArray(effort?.issues) ? effort.issues : [];
    for (const issue of issues) {
      if (!issue || issue.isOpen === false) continue;
      if (ticketGroupOf(issue, issues) === 'takeable') takeable += 1;
      const labels = Array.isArray(issue.labels) ? issue.labels : [];
      if (labels.includes('bug')) bug += 1;
      if (labels.length === 0 || labels.includes('needs-triage')) triage += 1;
    }
  }
  return { takeable, bug, triage };
}

export function summaryItems(snapshot = {}, workRoute = null) {
  const counts = summaryCounts(snapshot);
  const items = [
    {
      id: 'maps',
      label: '地图列表',
      tone: 'purple',
      icon: 'map',
      title: '按最近活动时间倒序查看地图列表',
      action: { type: 'open', view: 'maps' },
    },
    {
      id: 'takeable',
      label: '可接',
      count: counts.takeable,
      tone: 'green',
      icon: 'target',
      title: '可接 = 未认领可执行的任务数',
      action: { type: 'filter', filter: 'takeable', label: '' },
    },
    {
      id: 'bug',
      label: '故障',
      count: counts.bug,
      tone: 'red',
      icon: 'alert',
      title: '故障 = 未完成且带 bug 标签的任务数',
      action: { type: 'filter', filter: 'open', label: 'bug' },
    },
    {
      id: 'triage',
      label: '诊断',
      count: counts.triage,
      tone: 'amber',
      icon: 'search',
      title: '诊断 = 未完成且待分诊（无标签或 needs-triage）的任务数',
      action: { type: 'filter', filter: 'triage', label: '' },
    },
    {
      id: 'fixate',
      label: '沉淀',
      tone: 'purple',
      icon: 'note',
      title: '把沉淀提示词填入 Agent 输入框',
      action: { type: 'insertPrompt', text: fixatePrompt() },
    },
    {
      id: 'handoff',
      label: '交接',
      tone: 'blue',
      icon: 'handoff',
      title: '把交接提示词填入 Agent 输入框',
      action: { type: 'insertPrompt', text: handoffPrompt() },
    },
    {
      id: 'environment',
      label: '环境配置',
      tone: 'gray',
      icon: 'settings',
      title: '环境配置：切换后端与 Tracker 位置',
      action: { type: 'open', view: 'environment' },
    },
  ];
  const current = currentRouteItem(workRoute);
  if (current?.ticketKey) {
    const key = String(current.ticketKey).replace(/^#/, '');
    const state = String(current.state ?? '').trim().toLowerCase();
    const completed = ['closed', 'done', 'resolved', 'completed', 'complete'].includes(state);
    items.unshift({
      id: 'entry',
      label: `#${key}`,
      tone: completed ? 'gray' : 'blue',
      icon: 'pin',
      title: `当前任务：#${key} ${current.title ?? ''}${completed ? '（已完成）' : '（未完成）'}（点击看详情）`.trim(),
      action: { type: 'open', view: 'task' },
    });
  }
  return items;
}

export function summaryLine(snapshot) {
  if (!snapshot) return '';
  const parts = [];
  parts.push(`后端 ${snapshot.backend ?? '未知'}`);
  parts.push(`tracker ${snapshot.trackerRoot ?? '.'}`);
  if (snapshot.git?.branch) parts.push(`分支 ${snapshot.git.branch}`);
  if (snapshot.git?.worktrees?.length) parts.push(`worktree ${snapshot.git.worktrees.length}`);
  return parts.join(' · ');
}

export function summaryParts(snapshot) {
  const parts = summaryLine(snapshot).split(' · ');
  return {
    backendLine: parts.shift() ?? '',
    details: parts.length ? `· ${parts.join(' · ')}` : '',
  };
}

export function canEdit(snapshot) {
  return Boolean(
    snapshot?.writable &&
      snapshot?.capabilities?.write &&
      snapshot?.capabilities?.labels,
  );
}

export function nextStatus(issue) {
  return issue?.isOpen === false ? 'open' : 'done';
}
