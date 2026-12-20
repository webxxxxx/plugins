// Deck 面板纯逻辑单测：无 DOM、无浏览器。
import assert from 'node:assert/strict';
import {
  canComment,
  canEdit,
  filterAndSortTickets,
  healthPrompt,
  labelTone,
  parseDocumentSections,
  issueBlockedByOpen,
  issuePrompt,
  isAbsoluteLocalPath,
  joinLocalPath,
  locationArgs,
  mapPrompt,
  nextStatus,
  normalizeLocalPath,
  normalizeTheme,
  readTrackerBackends,
  readTrackerLocations,
  resolveBlockers,
  splitTrackerPath,
  statusLabel,
  summaryLine,
  summaryParts,
  ticketCounts,
  ticketGroupOf,
  ticketLabels,
  workspaceArgs,
  writeTrackerBackends,
  writeTrackerLocations,
} from '../package/payload/web/deck-panel-model.js';

const tickets = [
  { id: 'b', number: 2, title: '第二张', isOpen: true, labels: ['api', 'bug', 'needs-triage'], blockedBy: ['01'], blockedByIds: ['a'], path: '.scratch/x/issues/02-b.md' },
  { id: 'c', number: 3, title: '已完成', isOpen: false, status: 'done', labels: ['enhancement', 'ready-for-agent'], blockedBy: [], blockedByIds: [], path: '.scratch/x/issues/03-c.md' },
  { id: 'a', number: 1, title: '第一张', isOpen: true, labels: ['ui'], blockedBy: [], blockedByIds: [], path: '.scratch/x/issues/01-a.md', body: '正文' },
];
assert.equal(statusLabel(tickets[0]), 'open');
assert.equal(statusLabel(tickets[1]), 'done');
assert.equal(statusLabel({ isOpen: false }), 'closed');
assert.deepEqual(resolveBlockers(tickets[0], tickets), [
  { id: 'a', title: '第一张', isOpen: true },
]);
assert.equal(issueBlockedByOpen(tickets[0], tickets), true);
assert.equal(issueBlockedByOpen(tickets[2], tickets), false);
assert.equal(issueBlockedByOpen({ isOpen: true, blockedByIds: ['missing'] }, tickets), false);
assert.equal(resolveBlockers({ blockedByIds: ['missing'] }, tickets)[0].title, 'missing');

const prompt = issuePrompt({ ...tickets[2], path: '.scratch/x/issues/01-a.md', status: 'open' }, 'start');
assert.match(prompt, /开始处理 Deck 任务：第一张/);
assert.match(prompt, /路径：\.scratch\/x\/issues\/01-a\.md/);
const externalPrompt = issuePrompt(
  { ...tickets[2], path: '.scratch/x/issues/01-a.md', status: 'open' },
  'start',
  'D:\\work\\other',
);
assert.match(externalPrompt, /路径：D:\\work\\other\/\.scratch\/x\/issues\/01-a\.md/);
assert.match(prompt, /标签：ui/);
assert.match(prompt, /正文/);
const continued = issuePrompt({ ...tickets[2], body: 'x'.repeat(3000) }, 'continue');
assert.match(continued, /继续处理 Deck 任务/);
assert.ok(continued.length < 2000, '提示词正文需要截断');

const map = mapPrompt('x', {
  title: '地图标题',
  map: { path: '.scratch/x/map.md' },
  spec: { path: '.scratch/x/spec.md' },
  tickets,
}, 'continue');
assert.match(map, /继续 Deck 地图工作：地图标题/);
assert.match(map, /\.scratch\/x\/map\.md/);
assert.match(map, /#1 第一张/);
assert.match(map, /#2 第二张/);
assert.doesNotMatch(map, /#3 已完成/);
const externalMap = mapPrompt(
  'x',
  {
    title: '地图标题',
    map: { path: '.scratch/x/map.md' },
    spec: { path: '.scratch/x/spec.md' },
    tickets,
  },
  'continue',
  'D:\\work\\other',
);
assert.match(externalMap, /地图：D:\\work\\other\/\.scratch\/x\/map\.md/);
assert.match(externalMap, /#1 第一张（D:\\work\\other\/\.scratch\/x\/issues\/01-a\.md）/);

assert.equal(normalizeTheme('dark'), 'dark');
assert.equal(normalizeTheme('weird'), 'light');
assert.deepEqual(workspaceArgs('D:/work'), { workspace: 'D:/work' });
assert.deepEqual(workspaceArgs(''), {});
assert.equal(normalizeLocalPath('  D:\\work\\proj\\  '), 'D:\\work\\proj');
assert.equal(isAbsoluteLocalPath('D:\\work\\proj'), true);
assert.equal(isAbsoluteLocalPath('C:/work'), true);
assert.equal(isAbsoluteLocalPath('/repo/.scratch'), true);
assert.equal(isAbsoluteLocalPath('relative/project'), false);
assert.deepEqual(splitTrackerPath('D:\\work\\proj\\.scratch'), {
  parent: 'D:\\work\\proj',
  name: '.scratch',
  path: 'D:\\work\\proj\\.scratch',
});
assert.deepEqual(splitTrackerPath('/repo/.scratch/'), {
  parent: '/repo',
  name: '.scratch',
  path: '/repo/.scratch',
});
assert.equal(joinLocalPath('D:\\work\\proj', '.scratch/alpha/issues/01-a.md'), 'D:\\work\\proj/.scratch/alpha/issues/01-a.md');
assert.equal(joinLocalPath('D:\\work\\proj', 'D:\\other\\file.md'), 'D:\\other\\file.md');
assert.deepEqual(locationArgs({ workspace: 'D:\\work\\proj', trackerRoot: '' }), {
  workspace: 'D:\\work\\proj',
  trackerRoot: '',
});
const memoryStorage = {
  data: new Map(),
  getItem(key) {
    return this.data.get(key) ?? null;
  },
  setItem(key, value) {
    this.data.set(key, String(value));
  },
  removeItem(key) {
    this.data.delete(key);
  },
};
writeTrackerLocations(memoryStorage, {
  'D:\\work\\proj': { workspace: 'D:\\other', trackerRoot: '.scratch', label: 'D:\\other\\.scratch' },
});
assert.deepEqual(readTrackerLocations(memoryStorage)['D:\\work\\proj'], {
  workspace: 'D:\\other',
  trackerRoot: '.scratch',
  label: 'D:\\other\\.scratch',
});
writeTrackerLocations(memoryStorage, {});
assert.equal(readTrackerLocations(memoryStorage)['D:\\work\\proj'], undefined);
writeTrackerBackends(memoryStorage, { 'D:\\work\\proj': 'local-git' });
assert.deepEqual(readTrackerBackends(memoryStorage), { 'D:\\work\\proj': 'local-git' });
writeTrackerBackends(memoryStorage, {});
assert.deepEqual(readTrackerBackends(memoryStorage), {});
assert.equal(canEdit({ writable: true, capabilities: { write: true, labels: true } }), true);
assert.equal(canEdit({ writable: false, capabilities: { write: true, labels: true } }), false);
assert.equal(nextStatus({ isOpen: true }), 'done');
assert.equal(nextStatus({ isOpen: false }), 'open');
assert.match(
  summaryLine({
    backend: 'local-git',
    trackerRoot: '.scratch',
    git: { branch: 'main', worktrees: [{}, {}] },
  }),
  /后端 local-git · tracker \.scratch · 分支 main · worktree 2/,
);

assert.equal(ticketGroupOf(tickets[1], tickets), 'closed');
assert.equal(ticketGroupOf(tickets[0], tickets), 'blocked');
assert.equal(ticketGroupOf(tickets[2], tickets), 'takeable');
assert.equal(ticketGroupOf({ isOpen: true, status: 'claimed' }, tickets), 'claimed');
assert.deepEqual(ticketCounts(tickets, tickets), {
  takeable: 1,
  claimed: 0,
  blocked: 1,
  closed: 1,
  total: 3,
});
assert.deepEqual(ticketLabels(tickets), [
  'api',
  'bug',
  'enhancement',
  'needs-triage',
  'ready-for-agent',
  'ui',
]);
assert.equal(labelTone('bug'), 'red');
assert.equal(labelTone('needs-triage'), 'amber');
assert.equal(labelTone('ready-for-agent'), 'green');
assert.equal(labelTone('enhancement'), 'cyan');
assert.equal(labelTone('wayfinder:map'), 'purple');
assert.equal(labelTone('custom-label'), labelTone('custom-label'));
assert.deepEqual(
  filterAndSortTickets(tickets, { tickets, group: 'blocked' }).map((item) => item.id),
  ['b'],
);
assert.deepEqual(
  filterAndSortTickets(tickets, { tickets, label: 'ui', sort: 'title' }).map((item) => item.id),
  ['a'],
);
assert.deepEqual(
  filterAndSortTickets(
    [
      { id: '2', number: 2, title: 'B' },
      { id: '1', number: 1, title: 'A' },
    ],
    { sort: 'title' },
  ).map((item) => item.id),
  ['1', '2'],
);
assert.deepEqual(
  parseDocumentSections('导语一段\n\n## Destination\n\n目标\n\n## Notes\n\n- 笔记\n\n## 空\n'),
  [
    { title: '', content: '导语一段' },
    { title: 'Destination', content: '目标' },
    { title: 'Notes', content: '- 笔记' },
  ],
);
assert.deepEqual(parseDocumentSections('只有导语'), [{ title: '', content: '只有导语' }]);
assert.deepEqual(summaryParts({ backend: 'local-git', trackerRoot: '.scratch', git: { branch: 'main' } }), {
  backendLine: '后端 local-git',
  details: '· tracker .scratch · 分支 main',
});
assert.equal(canComment({ writable: true, capabilities: { comments: true } }), true);
assert.equal(canComment({ writable: false, capabilities: { comments: true } }), false);
assert.match(healthPrompt('D:\\work\\proj'), /工作区：D:\\work\\proj/);

console.log('deck panel model tests passed');
