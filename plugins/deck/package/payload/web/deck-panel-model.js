// Deck 面板的纯逻辑：提示词模板、分组、阻塞解析与摘要。无 DOM 依赖，可单测。

export const LIST_PAGE_SIZE = 50;

const CLOSED_STATUSES = new Set([
  'done',
  'closed',
  'resolved',
  'cancelled',
  'canceled',
  'wontfix',
  'completed',
  'fixed',
  'archived',
  '已关闭',
  '已完成',
  '已解决',
  '完成',
  '关闭',
]);

export function isClosedStatus(status) {
  const value = String(status ?? '').trim().toLowerCase();
  return value !== '' && CLOSED_STATUSES.has(value);
}

// DSH deck 关闭规格时不会改写 map.md；需求完成口径以 spec 关闭为准（ADR-0028），
// 因此面板把同 effort 已关闭的 spec 视为地图的有效完成态，不写回用户文件。
export function mapStatusWithSpec(map, spec) {
  const specStatus = typeof spec?.status === 'string' ? spec.status.trim() : '';
  if (isClosedStatus(specStatus)) return specStatus;
  return typeof map?.status === 'string' ? map.status.trim() : '';
}

export function normalizeMapView(view) {
  const map = view?.map;
  const spec = view?.spec;
  if (!map || !spec || !isClosedStatus(spec.status)) return view;
  const status = mapStatusWithSpec(map, spec);
  if (map.status === status) return view;
  return { ...view, map: { ...map, status } };
}

export function paginateList(items = [], limit = LIST_PAGE_SIZE) {
  const list = Array.isArray(items) ? items : [];
  const requested = Number(limit);
  const size = Math.max(
    LIST_PAGE_SIZE,
    Number.isFinite(requested) ? Math.trunc(requested) : LIST_PAGE_SIZE,
  );
  const visible = list.slice(0, size);
  return { items: visible, total: list.length, hasMore: list.length > visible.length };
}

function mergeEffort(existing, incoming) {
  if (!existing) return incoming;
  const existingIssues = Array.isArray(existing.issues) ? existing.issues : [];
  const incomingIssues = Array.isArray(incoming.issues) ? incoming.issues : [];
  const byId = new Map();
  for (const issue of existingIssues) byId.set(issue.id, issue);
  for (const issue of incomingIssues) byId.set(issue.id, issue);
  const issues = [];
  const seen = new Set();
  for (const issue of [...existingIssues, ...incomingIssues]) {
    if (seen.has(issue.id)) continue;
    seen.add(issue.id);
    issues.push(byId.get(issue.id));
  }
  const hasContainer = Boolean(incoming.map || incoming.spec);
  const hadContainer = Boolean(existing.map || existing.spec);
  const useIncomingMeta = hasContainer || !hadContainer;
  return {
    ...existing,
    ...incoming,
    title: useIncomingMeta ? (incoming.title ?? existing.title) : existing.title,
    path: useIncomingMeta ? (incoming.path ?? existing.path) : existing.path,
    open: useIncomingMeta ? (incoming.open ?? existing.open) : existing.open,
    map: incoming.map ?? existing.map ?? null,
    spec: incoming.spec ?? existing.spec ?? null,
    issues,
  };
}

// 远端 Issues 快照按页拉取时，在本地把已加载的多页合并成同一份视图。
export function mergeRemoteSnapshot(base, incoming) {
  if (!base) return incoming ?? null;
  if (!incoming) return base;
  const bySlug = new Map();
  const order = [];
  for (const list of [base.efforts ?? [], incoming.efforts ?? []]) {
    for (const effort of list) {
      if (!effort?.slug) continue;
      if (bySlug.has(effort.slug)) {
        bySlug.set(effort.slug, mergeEffort(bySlug.get(effort.slug), effort));
      } else {
        bySlug.set(effort.slug, mergeEffort(null, effort));
        order.push(effort.slug);
      }
    }
  }
  const warnings = [
    ...new Set([...(base.warnings ?? []), ...(incoming.warnings ?? [])]),
  ];
  return {
    ...base,
    ...incoming,
    efforts: order.map((slug) => bySlug.get(slug)),
    warnings,
    pagination: incoming.pagination ?? base.pagination,
  };
}

// 远端分页快照不会整库拉取；进入某个 effort 时直接从已加载的快照构造地图视图，
// 避免再触发一次全量拉取。未加载到的阻塞项 blockerOpen 为 null。
export function mapViewFromSnapshot(snapshot, slug) {
  const efforts = Array.isArray(snapshot?.efforts) ? snapshot.efforts : [];
  const effort = efforts.find((item) => item?.slug === slug);
  if (!effort) return null;
  const allIssues = efforts.flatMap((item) =>
    Array.isArray(item?.issues) ? item.issues : [],
  );
  const byId = new Map(allIssues.map((issue) => [issue.id, issue]));
  const tickets = Array.isArray(effort.issues) ? effort.issues : [];
  const edges = [];
  for (const issue of tickets) {
    for (const id of Array.isArray(issue?.blockedByIds) ? issue.blockedByIds : []) {
      const target = byId.get(id);
      edges.push({
        from: issue.id,
        to: id,
        blockerOpen: target ? target.isOpen !== false : null,
      });
    }
  }
  return normalizeMapView({
    effort: effort.slug,
    title: effort.title,
    map: effort.map ?? null,
    spec: effort.spec ?? null,
    tickets,
    edges,
  });
}

import { fixateText, handoffText, issueActionPrompt, mapActionPrompt } from './deck-prompts.js';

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

export function normalizeWorkspacePath(value) {
  let text = String(value ?? '').trim();
  if (!text) return '';
  if (text.startsWith('\\\\?\\UNC\\')) text = `\\\\${text.slice(8)}`;
  else if (/^\\\\\?\\[A-Za-z]:[\\/]/.test(text)) text = text.slice(4);
  return normalizeLocalPath(text);
}

/**
 * 票据会话的 workspace 是 `<project>/.worktrees/<key>`，但 deck tracker 始终在主项目根。
 * 这里只做路径词法归并；后端 Workspace::open 会再校验父目录的 `.git`。
 */
export function trackerWorkspaceForSession(value) {
  const path = normalizeWorkspacePath(value);
  if (!path) return '';
  const match = /^(.*)[\\/]\.worktrees[\\/][^\\/]+$/i.exec(path);
  return match?.[1] ? normalizeLocalPath(match[1]) : path;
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
  'wayfinder:grilling': 'orange',
  discussion: 'orange',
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
  const containerMatches = (item) => {
    const effort = String(item.effort ?? '');
    const base = effort.split('/').filter(Boolean).pop() ?? effort;
    return (
      item.effort === key ||
      item.slug === key ||
      item.id === key ||
      item.path === raw ||
      (item.containerKind === 'spec' &&
        (key === `${effort}/spec` || key === `${base}/spec` || key === 'spec'))
    );
  };
  const mapParent =
    (key ? maps.find(containerMatches) : null) ??
    maps.find((item) => item.effort === issue.effort);
  if (mapParent) {
    return {
      number: mapParent.effort || mapParent.slug || mapParent.id,
      title: mapParent.title || mapParent.effort || mapParent.slug,
      kind: mapParent.containerKind || 'map',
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
    if (issue?.mapItem && group !== 'all') return false;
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
      const field = sort === 'created' ? 'createdAt' : 'updatedAt';
      const fallback = (item) => Number(item?.[field] ?? item?.updatedAt ?? 0);
      const leftTime = fallback(left);
      const rightTime = fallback(right);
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
    const issues = Array.isArray(effort?.issues) ? effort.issues : [];
    const stats = {
      total: issues.length,
      closed: issues.filter((issue) => issue?.isOpen === false).length,
    };
    const updatedAt = issues.reduce(
      (latest, issue) => Math.max(latest, Number(issue?.updatedAt ?? 0)),
      0,
    );
    const pushContainer = (container, containerKind) => {
      const labels = [...new Set(Array.isArray(container.labels) ? container.labels : [])];
      if (containerKind === 'map' && !labels.includes('wayfinder:map')) {
        labels.push('wayfinder:map');
      }
      const status =
        containerKind === 'map'
          ? mapStatusWithSpec(container, spec)
          : typeof container.status === 'string'
            ? container.status.trim()
            : '';
      const id =
        containerKind === 'map'
          ? `effort:${effort.slug}`
          : map
            ? `effort:${effort.slug}:spec`
            : `effort:${effort.slug}`;
      items.push({
        id,
        path: container.path || effort.path,
        open: container.open || effort.open || null,
        effort: effort.slug,
        number: null,
        slug: effort.slug,
        title: container.title || effort.title || effort.slug,
        status: status || 'active',
        isOpen: !isClosedStatus(status),
        type: containerKind,
        containerKind,
        labels,
        blockedBy: [],
        blockedByIds: [],
        commentsCount: 0,
        updatedAt,
        stats,
        mapItem: true,
      });
    };
    if (map) pushContainer(map, 'map');
    if (spec) pushContainer(spec, 'spec');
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

const CONTAINER_ACTION_META = {
  spec: {
    empty: {
      label: '拆票',
      tone: 'amber',
      icon: 'branch',
      tip: '该规格还没有实施票：按 to-tickets 规则把它拆成实施票',
    },
    open: {
      label: '执行',
      tone: 'blue',
      icon: 'play',
      tip: '这张规格已有实施票：按 implement-spec 规则逐票推进',
    },
    done: {
      label: '完成',
      tone: 'green',
      icon: 'check',
      tip: '实施票已全部关闭：逐张核对验收判据，通过后关闭规格（人可重开）',
    },
  },
  map: {
    empty: {
      label: '检查',
      tone: 'amber',
      icon: 'search',
      tip: '检测空地图并补全 Destination，注入修复提示词',
    },
    open: {
      label: '执行',
      tone: 'purple',
      icon: 'play',
      tip: '从第一性原理推进该地图，注入开始提示词',
    },
    done: {
      label: '完成',
      tone: 'green',
      icon: 'check',
      tip: '核对地图是否真的走清：需要接着做就交棒 /to-spec → /to-tickets，不需要就在正文记下结论、留评论后关闭',
    },
  },
};

export function containerStateOf(input) {
  if (Array.isArray(input)) {
    if (input.length === 0) return 'empty';
    return input.every((ticket) => ticket?.isOpen === false) ? 'done' : 'open';
  }
  const total = Number(input?.total ?? input?.tickets?.length ?? 0);
  const closed = Number(input?.closed ?? 0);
  if (total === 0) return 'empty';
  return closed >= total ? 'done' : 'open';
}

export function containerActionMeta(kind, state) {
  const table = CONTAINER_ACTION_META[kind === 'spec' ? 'spec' : 'map'];
  return table[state] ?? table.open;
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
      number: target?.number ?? null,
      slug: target?.slug ?? null,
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

function normalizeTicketKey(value) {
  const key = String(value ?? '').trim();
  return /^\d+$/.test(key) ? key.replace(/^0+(?=\d)/, '') : key;
}

export function promptTicketRef(text) {
  const value = String(text ?? '');
  const command =
    /^\s*\/?(implement-spec|implement|triage|wayfinder|grill-with-docs|research|prototype)\b/.exec(
      value,
    );
  if (!command) return null;
  const rest = value.slice(command[0].length);
  const hash = /^[\s\S]*?#(?:([A-Za-z0-9_-]+(?:\/[A-Za-z0-9_-]+)*)\/)?(\d+)(?=\s|[^\w]|$)/.exec(
    rest,
  );
  if (hash) {
    return { key: normalizeTicketKey(hash[2]), effort: hash[1] || '' };
  }
  // 兼容 `/implement 09` 这类命令后直接跟票号的输入（没有 `#`）。
  const bare = /^\s+(\d+)(?=\s|[^\w]|$)/.exec(rest);
  if (bare) return { key: normalizeTicketKey(bare[1]), effort: '' };
  return null;
}

export function issuePrompt(issue, mode = 'start', workspace = '') {
  void mode;
  void workspace;
  const prompt = issueActionPrompt(issue);
  const key = issue?.number != null ? String(issue.number) : String(issue?.slug || issue?.id || '');
  if (!key) return prompt;
  const marker = prompt.indexOf('\n\n');
  if (marker < 0) return prompt;
  const scope = issue?.effort ? `、effort=${issue.effort}` : '';
  const reminder = `\n\n> 开工第一步：调用 deck_issue_report 上报当前票（key=${key}${scope}），保持 deck 胶囊显示当前任务。`;
  return `${prompt.slice(0, marker)}${reminder}${prompt.slice(marker)}`;
}

export function mapPrompt(effort, view, mode = 'continue', workspace = '', kind = '') {
  void mode;
  void workspace;
  const target = kind === 'spec' ? { ...view, map: null } : view;
  return mapActionPrompt(effort, target);
}

export function fixatePrompt() {
  return fixateText();
}

export function handoffPrompt() {
  return handoffText();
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

export function environmentSummaryItem() {
  return {
    id: 'environment',
    label: '设置',
    tone: 'gray',
    icon: 'settings',
    title: '设置：切换后端与 Tracker 位置',
    action: { type: 'open', view: 'environment' },
  };
}

export function summaryItems(snapshot = {}, workRoute = null) {
  const counts = summaryCounts(snapshot);
  const items = [
    {
      id: 'maps',
      label: '需求',
      tone: 'purple',
      icon: 'map',
      title: '按最近活动时间倒序查看需求',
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
    environmentSummaryItem(),
  ];
  const current = currentRouteItem(workRoute);
  if (current?.ticketKey) {
    const key = String(current.ticketKey).replace(/^#/, '');
    const routeTitle = String(current.title ?? '').trim();
    const candidates = (Array.isArray(snapshot?.efforts) ? snapshot.efforts : [])
      .flatMap((effort) =>
        (Array.isArray(effort?.issues) ? effort.issues : []).map((item) => ({
          item,
          effort: String(item?.effort ?? effort?.slug ?? '').trim(),
        })),
      )
      .filter(
        ({ item }) =>
          String(item?.number ?? '') === key ||
          String(item?.slug ?? '') === key ||
          String(item?.id ?? '') === key,
      );
    // 不同 effort 可能有相同票号；优先按标题锁定同一张票，避免把另一个 effort 的
    // 已完成同号票当成当前任务，导致刚开始的任务被标成灰色已完成。
    const matched =
      candidates.find(
        ({ item }) => routeTitle && String(item?.title ?? '').trim() === routeTitle,
      ) ?? null;
    const issue = matched?.item ?? null;
    const state = String((issue ? statusLabel(issue) : current.state) ?? '')
      .trim()
      .toLowerCase();
    const completed =
      issue?.isOpen === false ||
      ['closed', 'done', 'resolved', 'completed', 'complete'].includes(state);
    items.unshift({
      id: 'entry',
      label: `#${key}`,
      tone: completed ? 'gray' : 'blue',
      icon: 'mapPin',
      title: `当前任务：#${key} ${issue?.title ?? current.title ?? ''}${completed ? '（已完成）' : '（未完成）'}（点击看详情）`.trim(),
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
