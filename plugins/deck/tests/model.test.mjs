// Deck 面板纯逻辑单测：无 DOM、无浏览器。
import assert from 'node:assert/strict';
import {
  canEdit,
  groupIssues,
  issueBlockedByOpen,
  issuePrompt,
  mapPrompt,
  nextStatus,
  normalizeTheme,
  resolveBlockers,
  statusLabel,
  summaryLine,
  workspaceArgs,
} from '../package/payload/web/deck-panel-model.js';

const tickets = [
  { id: 'b', number: 2, title: '第二张', isOpen: true, labels: ['api'], blockedBy: ['01'], blockedByIds: ['a'], path: '.scratch/x/issues/02-b.md' },
  { id: 'c', number: 3, title: '已完成', isOpen: false, status: 'done', labels: [], blockedBy: [], blockedByIds: [], path: '.scratch/x/issues/03-c.md' },
  { id: 'a', number: 1, title: '第一张', isOpen: true, labels: ['ui'], blockedBy: [], blockedByIds: [], path: '.scratch/x/issues/01-a.md', body: '正文' },
];
const groups = groupIssues(tickets);
assert.deepEqual(groups.open.map((item) => item.id), ['a', 'b']);
assert.deepEqual(groups.closed.map((item) => item.id), ['c']);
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

assert.equal(normalizeTheme('dark'), 'dark');
assert.equal(normalizeTheme('weird'), 'light');
assert.deepEqual(workspaceArgs('D:/work'), { workspace: 'D:/work' });
assert.deepEqual(workspaceArgs(''), {});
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

console.log('deck panel model tests passed');
