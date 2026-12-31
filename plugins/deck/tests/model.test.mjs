// Deck 面板纯逻辑单测：无 DOM、无浏览器。
import assert from 'node:assert/strict';
import {
  canComment,
  canEdit,
  containerActionMeta,
  containerStateOf,
  environmentSummaryItem,
  filterAndSortTickets,
  fixatePrompt,
  isClosedStatus,
  labelTone,
  parseDocumentSections,
  issueBlockedByOpen,
  issuePrompt,
  isAbsoluteLocalPath,
  joinLocalPath,
  locationArgs,
  mapPrompt,
  mapStatusWithSpec,
  mapViewFromSnapshot,
  mergeRemoteSnapshot,
  nextStatus,
  normalizeLocalPath,
  normalizeMapView,
  normalizeWorkspacePath,
  normalizeTheme,
  LIST_PAGE_SIZE,
  paginateList,
  parentTicketOf,
  promptTicketRef,
  resolveBlockers,
  splitTrackerPath,
  statusLabel,
  summaryCounts,
  summaryItems,
  summaryLine,
  summaryParts,
  ticketCounts,
  ticketGroupOf,
  ticketLabels,
  trackerWorkspaceForSession,
  unifiedListItems,
  workspaceArgs,
} from '../package/payload/web/deck-panel-model.js';
import { fallbackLabelFor } from '../package/payload/web/deck-prompts.js';

const tickets = [
  { id: 'b', number: 2, title: '第二张', isOpen: true, labels: ['api', 'bug', 'needs-triage'], blockedBy: ['01'], blockedByIds: ['a'], path: '.scratch/x/issues/02-b.md' },
  { id: 'c', number: 3, title: '已完成', isOpen: false, status: 'done', labels: ['enhancement', 'ready-for-agent'], blockedBy: [], blockedByIds: [], path: '.scratch/x/issues/03-c.md' },
  { id: 'a', number: 1, title: '第一张', isOpen: true, labels: ['ui'], blockedBy: [], blockedByIds: [], path: '.scratch/x/issues/01-a.md', body: '正文' },
];
assert.deepEqual(promptTicketRef('/implement #3'), { key: '3', effort: '' });
assert.deepEqual(promptTicketRef('/implement\n#3\n\n按 /implement 技能实施这张票。'), {
  key: '3',
  effort: '',
});
assert.deepEqual(promptTicketRef('/implement #pdf-edit/4'), { key: '4', effort: 'pdf-edit' });
assert.deepEqual(promptTicketRef('implement #3'), { key: '3', effort: '' });
assert.equal(promptTicketRef('请帮我看看 #3'), null);
assert.deepEqual(promptTicketRef('/implement 09'), { key: '9', effort: '' });
assert.deepEqual(promptTicketRef('/implement #09'), { key: '9', effort: '' });
assert.deepEqual(promptTicketRef('/implement\n09\n\n按 /implement 技能实施这张票。'), {
  key: '9',
  effort: '',
});
assert.deepEqual(promptTicketRef('/triage 12 先看看'), { key: '12', effort: '' });
assert.deepEqual(promptTicketRef('/implement #pdf-edit/09'), { key: '9', effort: 'pdf-edit' });
assert.deepEqual(promptTicketRef('/implement #pdf-edit/zh-font-edit/4'), {
  key: '4',
  effort: 'pdf-edit/zh-font-edit',
});
assert.equal(promptTicketRef('/implement 说明里提到 09'), null);
assert.equal(promptTicketRef('看看 09'), null);

assert.equal(statusLabel(tickets[0]), 'open');
assert.equal(statusLabel(tickets[1]), 'done');
assert.equal(statusLabel({ isOpen: false }), 'closed');
assert.deepEqual(resolveBlockers(tickets[0], tickets), [
  { id: 'a', number: 1, slug: null, title: '第一张', isOpen: true },
]);
assert.equal(issueBlockedByOpen(tickets[0], tickets), true);
assert.equal(issueBlockedByOpen(tickets[2], tickets), false);
assert.equal(issueBlockedByOpen({ isOpen: true, blockedByIds: ['missing'] }, tickets), false);
assert.equal(resolveBlockers({ blockedByIds: ['missing'] }, tickets)[0].title, 'missing');

const prompt = issuePrompt({ ...tickets[2], path: '.scratch/x/issues/01-a.md', status: 'open' }, 'start');
assert.match(prompt, /^\/wayfinder\n#1\n/);
assert.match(prompt, /请按 wayfinder 技能推进这张票/);
assert.doesNotMatch(prompt, /路径：\.scratch/);
const externalPrompt = issuePrompt(
  { ...tickets[2], path: '.scratch/x/issues/01-a.md', status: 'open' },
  'start',
  'D:\\work\\other',
);
assert.equal(externalPrompt, prompt);
const continued = issuePrompt({ ...tickets[2], body: 'x'.repeat(3000) }, 'continue');
assert.equal(continued, prompt);
assert.match(issuePrompt({ ...tickets[2], labels: ['ready-for-agent'] }), /^\/implement\n#1\n/);
assert.match(
  issuePrompt({ ...tickets[2], labels: ['ready-for-agent'] }),
  /按 \/implement 技能实施这张票/,
);
assert.match(issuePrompt({ ...tickets[2], labels: ['bug'] }), /按 \/implement 技能修复这个 bug/);
assert.match(issuePrompt({ ...tickets[2], labels: ['needs-triage'] }), /^\/triage\n#1\n/);
assert.match(issuePrompt({ ...tickets[2], labels: [] }), /按 \/triage 技能诊断这张 issue/);
assert.match(issuePrompt({ ...tickets[2], labels: ['ready-for-human'] }), /这张票停在 ready-for-human/);
assert.match(issuePrompt({ ...tickets[2], labels: ['needs-info'] }), /这张票停在 needs-info/);
assert.match(issuePrompt({ ...tickets[2], labels: ['wayfinder:grilling'] }), /^\/wayfinder\n#1\n/);
assert.match(issuePrompt({ ...tickets[2], labels: ['wayfinder:prototype'] }), /定版与移交/);

const map = mapPrompt('x', {
  title: '地图标题',
  map: { path: '.scratch/x/map.md' },
  spec: { path: '.scratch/x/spec.md' },
  tickets,
}, 'continue');
assert.match(map, /^\/wayfinder #x\n\n/);
assert.match(map, /请按 wayfinder 技能推进这张 map/);
assert.doesNotMatch(map, /#3 已完成/);
const specOnlyPrompt = mapPrompt('x', {
  title: '规格标题',
  map: null,
  spec: { path: '.scratch/x/spec.md' },
  tickets: [tickets[0]],
});
assert.match(specOnlyPrompt, /^\/implement-spec\n#x\/spec\n\n/);
const inspectPrompt = mapPrompt('x', {
  title: '空地图',
  map: { path: '.scratch/x/map.md' },
  tickets: [],
});
assert.match(inspectPrompt, /目标 map/);
assert.match(inspectPrompt, /面板中显示为 0\/0/);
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
assert.equal(externalMap, map);

assert.equal(normalizeTheme('dark'), 'dark');
assert.equal(normalizeTheme('weird'), 'light');
assert.deepEqual(workspaceArgs('D:/work'), { workspace: 'D:/work' });
assert.deepEqual(workspaceArgs(''), {});
assert.equal(normalizeLocalPath('  D:\\work\\proj\\  '), 'D:\\work\\proj');
assert.equal(
  normalizeWorkspacePath('\\\\?\\D:\\test\\.worktrees\\todo-req-0001-7'),
  'D:\\test\\.worktrees\\todo-req-0001-7',
);
assert.equal(
  trackerWorkspaceForSession('\\\\?\\D:\\test\\.worktrees\\todo-req-0001-7'),
  'D:\\test',
);
assert.equal(trackerWorkspaceForSession('D:/test/.worktrees/todo-req-0001-7'), 'D:/test');
assert.equal(
  trackerWorkspaceForSession('\\\\?\\UNC\\server\\share\\proj\\.worktrees\\ticket-1'),
  '\\\\server\\share\\proj',
);
assert.equal(trackerWorkspaceForSession('D:\\test'), 'D:\\test');
assert.equal(trackerWorkspaceForSession(''), '');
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
assert.equal(canEdit({ writable: true, capabilities: { write: true, labels: true } }), true);
assert.equal(canEdit({ writable: false, capabilities: { write: true, labels: true } }), false);
assert.deepEqual(
  summaryCounts({
    efforts: [
      { issues: tickets },
      {
        issues: [
          { id: 'd', isOpen: true, labels: [] },
          { id: 'e', isOpen: true, labels: ['bug'] },
        ],
      },
    ],
  }),
  { takeable: 3, bug: 2, triage: 2 },
);
const summary = summaryItems({ efforts: [{ issues: tickets }] });
assert.deepEqual(
  summary.slice(1, 4).map((item) => [item.id, item.label, item.count, item.tone]),
  [
    ['takeable', '可接', 1, 'green'],
    ['bug', '故障', 1, 'red'],
    ['triage', '诊断', 1, 'amber'],
  ],
);
assert.equal(summary[0].id, 'maps');
assert.equal(summary[0].label, '需求');
assert.deepEqual(summary[0].action, { type: 'open', view: 'maps' });
assert.deepEqual(summary[3].action, {
  type: 'filter',
  filter: 'triage',
  label: '',
});
assert.deepEqual(
  filterAndSortTickets(
    [...tickets, { id: 'u', number: 4, title: '未分诊', isOpen: true, labels: [], blockedBy: [], blockedByIds: [] }],
    { group: 'triage' },
  ).map((item) => item.id),
  ['b', 'u'],
);
assert.deepEqual(summary[4].action, {
  type: 'insertPrompt',
  text: fixatePrompt(),
});
assert.equal(summary[6].id, 'environment');
assert.equal(summary[6].label, '设置');
assert.deepEqual(summary[6].action, { type: 'open', view: 'environment' });
assert.deepEqual(summary[6], environmentSummaryItem());
const routed = summaryItems(
  { efforts: [] },
  {
    groups: [
      {
        currentSession: true,
        items: [
          { ticketKey: '1', title: '旧票', state: 'closed', actionAt: 1 },
          { ticketKey: '1132', title: '当前工单', state: 'open', actionAt: 2 },
        ],
      },
    ],
  },
);
assert.equal(routed[0].id, 'entry');
assert.equal(routed[0].label, '#1132');
assert.equal(routed[0].icon, 'mapPin');
assert.equal(routed[0].tone, 'blue');
assert.deepEqual(routed[0].action, { type: 'open', view: 'task' });
assert.equal(routed[1].id, 'maps');
const closedRoute = summaryItems(
  { efforts: [] },
  {
    groups: [
      {
        currentSession: true,
        items: [{ ticketKey: '7', title: '已完成票', state: 'closed', actionAt: 3 }],
      },
    ],
  },
);
assert.equal(closedRoute[0].tone, 'gray');
assert.deepEqual(closedRoute[0].action, { type: 'open', view: 'task' });
const snapshotCompletedRoute = summaryItems(
  {
    efforts: [
      {
        slug: 'pdf-edit',
        issues: [
          {
            id: 'i4',
            number: 4,
            title: '04: 文字样式',
            status: 'done',
            isOpen: false,
            labels: ['enhancement'],
          },
        ],
      },
    ],
  },
  {
    groups: [
      {
        currentSession: true,
        items: [{ ticketKey: '#4', title: '04: 文字样式', state: 'open', actionAt: 5 }],
      },
    ],
  },
);
assert.equal(snapshotCompletedRoute[0].label, '#4');
assert.equal(snapshotCompletedRoute[0].tone, 'gray');
assert.ok(snapshotCompletedRoute[0].title.includes('已完成'));
const snapshotReopenedRoute = summaryItems(
  {
    efforts: [
      {
        slug: 'pdf-edit',
        issues: [
          { id: 'i4', number: 4, title: '04: 文字样式', status: 'open', isOpen: true, labels: [] },
        ],
      },
    ],
  },
  {
    groups: [
      {
        currentSession: true,
        items: [{ ticketKey: '#4', title: '04: 文字样式', state: 'done', actionAt: 5 }],
      },
    ],
  },
);
assert.equal(snapshotReopenedRoute[0].tone, 'blue');
const collidingNumbersRoute = summaryItems(
  {
    efforts: [
      {
        slug: 'pdf-edit',
        issues: [
          {
            id: 'old-1',
            number: 1,
            title: '01: inspect 骨架',
            status: 'done',
            isOpen: false,
            labels: [],
          },
        ],
      },
      {
        slug: 'pdf-edit-web-ui',
        issues: [
          {
            id: 'new-1',
            number: 1,
            title: '01: 路径参数接受 blob',
            status: 'open',
            isOpen: true,
            labels: [],
          },
        ],
      },
    ],
  },
  {
    groups: [
      {
        currentSession: true,
        items: [
          {
            ticketKey: '1',
            title: '01: 路径参数接受 blob',
            state: 'open',
            actionAt: 6,
          },
        ],
      },
    ],
  },
);
assert.equal(collidingNumbersRoute[0].tone, 'blue');
assert.ok(collidingNumbersRoute[0].title.includes('未完成'));
const unified = unifiedListItems({
  efforts: [
    {
      slug: 'alpha',
      title: 'Alpha',
      path: '.scratch/alpha',
      map: {
        path: '.scratch/alpha/map.md',
        title: 'Alpha 地图',
        status: 'active',
        labels: ['custom'],
      },
      issues: [{ id: 'i1', number: 1, title: '票一', isOpen: true, labels: ['bug'] }],
    },
  ],
});
assert.equal(unified.length, 2);
assert.equal(unified[0].mapItem, true);
assert.equal(unified[0].title, 'Alpha 地图');
assert.deepEqual(unified[0].labels, ['custom', 'wayfinder:map']);
assert.equal(unified[1].mapItem, false);
const specOnly = unifiedListItems({
  efforts: [
    {
      slug: 'legacy',
      title: 'Legacy',
      path: '.scratch/legacy',
      map: null,
      spec: {
        path: '.scratch/legacy/spec.md',
        title: 'Spec: legacy',
        status: null,
        labels: [],
      },
      issues: [{ id: 'i2', effort: 'legacy', number: 2, title: '规格子票', isOpen: true, labels: [] }],
    },
  ],
});
assert.equal(specOnly.length, 2);
assert.equal(specOnly[0].mapItem, true);
assert.equal(specOnly[0].containerKind, 'spec');
assert.equal(specOnly[0].title, 'Spec: legacy');
assert.deepEqual(specOnly[0].labels, []);
assert.equal(specOnly[1].mapItem, false);
const specWithLabel = unifiedListItems({
  efforts: [
    {
      slug: 'labeled-spec',
      map: null,
      spec: { path: 'spec.md', title: '规格', labels: ['custom'] },
      issues: [],
    },
  ],
});
assert.deepEqual(specWithLabel[0].labels, ['custom']);
const bothContainers = unifiedListItems({
  efforts: [
    {
      slug: 'both',
      title: 'Both',
      path: '.scratch/both',
      map: { path: '.scratch/both/map.md', title: '地图', status: 'active', labels: [] },
      spec: { path: '.scratch/both/spec.md', title: '规格', status: 'open', labels: [] },
      issues: [
        { id: '.scratch/both/issues/01-a.md', number: 1, title: '票一', isOpen: true, labels: [] },
        { id: '.scratch/both/issues/02-b.md', number: 2, title: '票二', isOpen: false, labels: [] },
      ],
    },
  ],
});
assert.deepEqual(
  bothContainers.filter((item) => item.mapItem).map((item) => [item.id, item.containerKind]),
  [
    ['effort:both', 'map'],
    ['effort:both:spec', 'spec'],
  ],
);
assert.deepEqual(bothContainers.find((item) => item.id === 'effort:both:spec').stats, {
  total: 2,
  closed: 1,
});
assert.equal(mapStatusWithSpec({ status: 'active' }, { status: 'closed' }), 'closed');
assert.equal(mapStatusWithSpec({ status: 'closed' }, { status: 'open' }), 'closed');
assert.equal(mapStatusWithSpec({ status: 'active' }, { status: 'open' }), 'active');
assert.equal(mapStatusWithSpec({ status: 'active' }, null), 'active');
assert.equal(mapStatusWithSpec({ status: 'active' }, { status: '' }), 'active');
const closedSpecSnapshot = {
  efforts: [
    {
      slug: 'closed-spec',
      title: '已完成需求',
      path: '.scratch/closed-spec',
      map: { path: '.scratch/closed-spec/map.md', title: '地图', status: 'active', labels: [] },
      spec: { path: '.scratch/closed-spec/spec.md', title: '规格', status: 'closed', labels: [] },
      issues: [
        {
          id: '.scratch/closed-spec/issues/01-a.md',
          path: '.scratch/closed-spec/issues/01-a.md',
          number: 1,
          title: '票一',
          status: 'closed',
          isOpen: false,
          labels: [],
        },
      ],
    },
  ],
};
const closedSpecItems = unifiedListItems(closedSpecSnapshot);
const closedSpecMap = closedSpecItems.find(
  (item) => item.id === 'effort:closed-spec',
);
const closedSpecSpec = closedSpecItems.find(
  (item) => item.id === 'effort:closed-spec:spec',
);
assert.equal(closedSpecMap.containerKind, 'map');
assert.equal(closedSpecMap.status, 'closed');
assert.equal(closedSpecMap.isOpen, false);
assert.equal(closedSpecSpec.status, 'closed');
assert.equal(closedSpecItems.find((item) => item.mapItem === false).isOpen, false);
const closedSpecView = mapViewFromSnapshot(closedSpecSnapshot, 'closed-spec');
assert.equal(closedSpecView.map.status, 'closed');
assert.equal(closedSpecView.spec.status, 'closed');
assert.equal(closedSpecSnapshot.efforts[0].map.status, 'active');
assert.notEqual(closedSpecView.map, closedSpecSnapshot.efforts[0].map);
const normalizedMapView = normalizeMapView({
  effort: 'closed-spec',
  map: { status: 'active' },
  spec: { status: 'done' },
});
assert.equal(normalizedMapView.map.status, 'done');
assert.equal(
  normalizeMapView({
    effort: 'open-spec',
    map: { status: 'closed' },
    spec: { status: 'open' },
  }).map.status,
  'closed',
);
const openSpecMap = unifiedListItems({
  efforts: [
    {
      slug: 'open-spec',
      map: { path: 'map.md', status: 'closed', labels: [] },
      spec: { path: 'spec.md', status: 'open', labels: [] },
      issues: [],
    },
  ],
}).find((item) => item.containerKind === 'map');
assert.equal(openSpecMap.status, 'closed');
assert.equal(openSpecMap.isOpen, false);
const noSpecMap = unifiedListItems({
  efforts: [
    {
      slug: 'no-spec',
      map: { path: 'map.md', status: 'active', labels: [] },
      spec: null,
      issues: [],
    },
  ],
}).find((item) => item.containerKind === 'map');
assert.equal(noSpecMap.status, 'active');
assert.equal(noSpecMap.isOpen, true);
assert.deepEqual(
  filterAndSortTickets(bothContainers, { tickets: bothContainers, group: 'triage' }).map(
    (item) => item.id,
  ),
  ['.scratch/both/issues/01-a.md'],
);
assert.equal(
  filterAndSortTickets(bothContainers, { tickets: bothContainers, group: 'all' }).length,
  4,
);
assert.equal(isClosedStatus('cancelled'), true);
assert.equal(isClosedStatus('已关闭'), true);
assert.equal(isClosedStatus('active'), false);
assert.equal(isClosedStatus(''), false);
for (const [ticketsInput, expected] of [
  [[], 'empty'],
  [[{ isOpen: true }], 'open'],
  [[{ isOpen: false }], 'done'],
  [[{ isOpen: false }, { isOpen: true }], 'open'],
  [{ total: 0, closed: 0 }, 'empty'],
  [{ total: 2, closed: 2 }, 'done'],
]) {
  assert.equal(containerStateOf(ticketsInput), expected);
}
assert.equal(containerActionMeta('spec', 'empty').label, '拆票');
assert.equal(containerActionMeta('spec', 'open').label, '执行');
assert.equal(containerActionMeta('spec', 'done').label, '完成');
assert.equal(containerActionMeta('map', 'empty').label, '检查');
assert.equal(containerActionMeta('map', 'done').label, '完成');
const specKindPrompt = mapPrompt(
  'both',
  {
    title: '地图',
    map: { path: '.scratch/both/map.md' },
    spec: { path: '.scratch/both/spec.md' },
    tickets: [],
  },
  'continue',
  '',
  'spec',
);
assert.match(specKindPrompt, /^\/to-tickets\n#both\/spec\n/);
const specKindDonePrompt = mapPrompt(
  'both',
  {
    title: '地图',
    map: { path: '.scratch/both/map.md' },
    spec: { path: '.scratch/both/spec.md' },
    tickets: [{ id: 'i', isOpen: false }],
  },
  'continue',
  '',
  'spec',
);
assert.match(specKindDonePrompt, /这张规格 issue（#both\/spec）下面的实施 issue 已经全部关闭（1\/1）/);
const specParent = parentTicketOf(specOnly[1], specOnly);
assert.equal(specParent.kind, 'spec');
assert.equal(specParent.number, 'legacy');
assert.equal(specParent.title, 'Spec: legacy');
const parent = parentTicketOf(
  { ...unified[1], partOf: 'alpha' },
  unified,
);
assert.equal(parent.number, 'alpha');
assert.equal(parent.title, 'Alpha 地图');
assert.equal(parent.kind, 'map');
const nested = unifiedListItems({
  efforts: [
    {
      slug: 'alpha',
      map: null,
      issues: [
        { id: '.scratch/alpha/issues/01-parent.md', number: 1, slug: 'parent', title: '父票', isOpen: true, labels: [] },
        { id: '.scratch/alpha/issues/02-child.md', number: 2, slug: 'child', title: '子票', isOpen: true, labels: [], partOf: '1' },
      ],
    },
  ],
});
const nestedParent = parentTicketOf(nested[1], nested);
assert.equal(nestedParent.number, '1');
assert.equal(nestedParent.title, '父票');
assert.equal(nestedParent.kind, 'issue');
const nestedSpecItems = unifiedListItems({
  efforts: [
    {
      slug: 'pdf-edit/zh-font-edit',
      title: '中文规格',
      map: null,
      spec: { path: '.scratch/pdf-edit/zh-font-edit/spec.md', title: '中文规格', status: 'open' },
      issues: [
        {
          id: '.scratch/pdf-edit/zh-font-edit/issues/12-multi.md',
          path: '.scratch/pdf-edit/zh-font-edit/issues/12-multi.md',
          effort: 'pdf-edit/zh-font-edit',
          number: 12,
          title: '多 Tj 行匹配',
          isOpen: true,
          labels: [],
          partOf: 'zh-font-edit/spec',
        },
      ],
    },
  ],
});
assert.deepEqual(nestedSpecItems[0].stats, { total: 1, closed: 0 });
const nestedSpecParent = parentTicketOf(nestedSpecItems[1], nestedSpecItems);
assert.equal(nestedSpecParent.kind, 'spec');
assert.equal(nestedSpecParent.number, 'pdf-edit/zh-font-edit');
assert.equal(parentTicketOf({ ...nestedSpecItems[1], partOf: 'pdf-edit/zh-font-edit/spec' }, nestedSpecItems).kind, 'spec');
assert.equal(parentTicketOf({ ...nestedSpecItems[1], partOf: '00' }, nestedSpecItems).kind, 'spec');
assert.deepEqual(
  filterAndSortTickets(tickets, { tickets, group: 'open' }).map((item) => item.id),
  ['a', 'b'],
);
assert.equal(nextStatus({ isOpen: true }), 'done');
assert.equal(nextStatus({ isOpen: false }), 'open');
assert.equal(
  summaryLine({
    backend: 'local-markdown',
    trackerRoot: '.scratch',
  }),
  '后端 local-markdown · tracker .scratch',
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
assert.equal(labelTone('wayfinder:grilling'), 'orange');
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
  filterAndSortTickets(
    [
      { id: 'old', updatedAt: 999, createdAt: 10 },
      { id: 'new', updatedAt: 100, createdAt: 20 },
    ],
    { sort: 'created' },
  ).map((item) => item.id),
  ['old', 'new'],
);
assert.deepEqual(
  filterAndSortTickets(
    [
      { id: 'old', updatedAt: 100 },
      { id: 'new', updatedAt: 200 },
    ],
    { sort: 'updated' },
  ).map((item) => item.id),
  ['new', 'old'],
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
assert.deepEqual(summaryParts({ backend: 'local-markdown', trackerRoot: '.scratch' }), {
  backendLine: '后端 local-markdown',
  details: '· tracker .scratch',
});
assert.equal(canComment({ writable: true, capabilities: { comments: true } }), true);
assert.equal(canComment({ writable: false, capabilities: { comments: true } }), false);

const paged = paginateList(Array.from({ length: 120 }, (_, index) => index), LIST_PAGE_SIZE);
assert.equal(LIST_PAGE_SIZE, 50);
assert.equal(paged.items.length, 50);
assert.equal(paged.total, 120);
assert.equal(paged.hasMore, true);
assert.equal(paginateList([1, 2], LIST_PAGE_SIZE).hasMore, false);
assert.equal(paginateList(Array.from({ length: 120 }, (_, index) => index), 100).items.length, 100);


assert.equal(fallbackLabelFor({ labels: [] }), 'needs-triage');
assert.equal(fallbackLabelFor({ labels: ['frontend'] }), 'wayfinder:task');
assert.equal(fallbackLabelFor({ labels: ['wayfinder:grilling'] }), '');
assert.equal(fallbackLabelFor({ labels: ['needs-triage', 'bug'] }), '');
assert.equal(fallbackLabelFor({ labels: ['ready-for-agent'] }), '');

const pageOne = {
  backend: 'github-issues',
  efforts: [
    {
      slug: 'alpha',
      title: 'alpha',
      path: '#alpha',
      open: { kind: 'url', url: 'https://github.com/o/r' },
      map: null,
      spec: null,
      issues: [
        {
          id: '#1',
          title: '任务一',
          effort: 'alpha',
          isOpen: true,
          blockedByIds: ['#2', '#99'],
        },
      ],
    },
  ],
  warnings: ['旧警告'],
  pagination: { page: 1, pageSize: 50, hasMore: true },
};
const pageTwo = {
  backend: 'github-issues',
  efforts: [
    {
      slug: 'alpha',
      title: 'Alpha 地图',
      path: '#10',
      open: { kind: 'url', url: 'https://github.com/o/r/issues/10' },
      map: { path: '#10', title: 'Alpha 地图' },
      spec: null,
      issues: [
        { id: '#2', title: '任务二', effort: 'alpha', isOpen: false, blockedByIds: [] },
        { id: '#1', title: '任务一（更新）', effort: 'alpha', isOpen: true, blockedByIds: ['#2', '#99'] },
      ],
    },
    {
      slug: 'beta',
      title: 'beta',
      path: '#beta',
      open: { kind: 'url', url: 'https://github.com/o/r' },
      map: null,
      spec: null,
      issues: [],
    },
  ],
  warnings: ['新警告'],
  pagination: { page: 2, pageSize: 50, hasMore: false },
};
const merged = mergeRemoteSnapshot(pageOne, pageTwo);
assert.equal(merged.efforts.length, 2);
const alpha = merged.efforts.find((effort) => effort.slug === 'alpha');
assert.equal(alpha.map.path, '#10');
assert.equal(alpha.title, 'Alpha 地图');
assert.deepEqual(alpha.issues.map((issue) => issue.id), ['#1', '#2']);
assert.equal(alpha.issues[0].title, '任务一（更新）');
assert.deepEqual(merged.warnings, ['旧警告', '新警告']);
assert.equal(merged.pagination.page, 2);
assert.equal(merged.pagination.hasMore, false);
assert.equal(mergeRemoteSnapshot(null, pageOne), pageOne);

const alphaView = mapViewFromSnapshot(merged, 'alpha');
assert.equal(alphaView.effort, 'alpha');
assert.equal(alphaView.map.path, '#10');
assert.deepEqual(alphaView.tickets.map((issue) => issue.id), ['#1', '#2']);
assert.deepEqual(alphaView.edges, [
  { from: '#1', to: '#2', blockerOpen: false },
  { from: '#1', to: '#99', blockerOpen: null },
]);
assert.equal(mapViewFromSnapshot(merged, 'missing'), null);

console.log('deck panel model tests passed');
