// Deck 面板的纯逻辑：提示词模板、分组、阻塞解析与摘要。无 DOM 依赖，可单测。

export function normalizeTheme(theme) {
  return theme === 'dark' ? 'dark' : 'light';
}

export function workspaceArgs(workspace) {
  return workspace ? { workspace: String(workspace) } : {};
}

export const TRACKER_LOCATIONS_KEY = 'deck.tracker.locations.v1';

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

export function readTrackerLocations(storage) {
  if (!storage) return {};
  try {
    const raw = storage.getItem(TRACKER_LOCATIONS_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {};
    const result = {};
    for (const [key, value] of Object.entries(parsed)) {
      if (!value || typeof value !== 'object') continue;
      const workspace = typeof value.workspace === 'string' ? value.workspace : '';
      const trackerRoot = typeof value.trackerRoot === 'string' ? value.trackerRoot : '';
      const label = typeof value.label === 'string' ? value.label : '';
      if (!workspace && !trackerRoot) continue;
      result[key] = { workspace, trackerRoot, label };
    }
    return result;
  } catch {
    return {};
  }
}

export function writeTrackerLocations(storage, locations) {
  if (!storage) return;
  try {
    const keys = Object.keys(locations ?? {});
    if (keys.length === 0) storage.removeItem(TRACKER_LOCATIONS_KEY);
    else storage.setItem(TRACKER_LOCATIONS_KEY, JSON.stringify(locations));
  } catch (error) {
    console.warn('保存 Deck tracker 位置失败', error);
  }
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

export function groupIssues(issues = []) {
  const open = [];
  const closed = [];
  for (const issue of issues) {
    if (issue?.isOpen === false) closed.push(issue);
    else open.push(issue);
  }
  const byOrder = (left, right) =>
    (left.number ?? Number.MAX_SAFE_INTEGER) - (right.number ?? Number.MAX_SAFE_INTEGER) ||
    String(left.path ?? '').localeCompare(String(right.path ?? ''));
  open.sort(byOrder);
  closed.sort(byOrder);
  return { open, closed };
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

export function summaryLine(snapshot) {
  if (!snapshot) return '';
  const parts = [];
  parts.push(`后端 ${snapshot.backend ?? '未知'}`);
  parts.push(`tracker ${snapshot.trackerRoot ?? '.'}`);
  if (snapshot.git?.branch) parts.push(`分支 ${snapshot.git.branch}`);
  if (snapshot.git?.worktrees?.length) parts.push(`worktree ${snapshot.git.worktrees.length}`);
  return parts.join(' · ');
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
