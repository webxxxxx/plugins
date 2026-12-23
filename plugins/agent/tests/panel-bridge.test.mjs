// 面板消息桥纯协议单测：不依赖浏览器。
import assert from 'node:assert/strict';
import {
  PANEL_PROTOCOL_VERSION,
  buildPanelMessage,
  panelPlacement,
  resolvePanelEntryUrl,
  validatePanelMessage,
  validatePanelToken,
} from '../webxui/client/extensions/panel-bridge.mjs';

const allPermissions = [
  'context.read',
  'composer.insert',
  'file.open',
  'file.reveal',
];

const validReady = validatePanelMessage(
  { source: 'agent-panel', version: 1, type: 'ready' },
  [],
);
assert.equal(validReady.ok, true);
assert.equal(validReady.message.type, 'ready');

assert.equal(
  validatePanelMessage({ source: 'other', version: 1, type: 'ready' }, []).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: PANEL_PROTOCOL_VERSION + 1, type: 'ready' },
    [],
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage({ source: 'agent-panel', version: 1, type: 'unknown' }, []).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'ready', extra: 'x' },
    [],
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'insertPrompt', text: '继续' },
    [],
  ).ok,
  false,
);
const insert = validatePanelMessage(
  { source: 'agent-panel', version: 1, type: 'insertPrompt', text: '继续', send: true },
  allPermissions,
);
assert.equal(insert.ok, true);
assert.equal(insert.message.send, true);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'insertPrompt', text: '   ' },
    allPermissions,
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'insertPrompt', text: 'x'.repeat(8001) },
    allPermissions,
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'insertPrompt', text: 'ok', body: 'x' },
    allPermissions,
  ).ok,
  false,
);
const newSession = validatePanelMessage(
  { source: 'agent-panel', version: 1, type: 'newSession', text: '/implement 01' },
  allPermissions,
);
assert.equal(newSession.ok, true);
assert.equal(newSession.message.text, '/implement 01');
const newSessionWithTitle = validatePanelMessage(
  {
    source: 'agent-panel',
    version: 1,
    type: 'newSession',
    text: '/implement 01',
    title: '修复 PDF 编辑权限',
  },
  allPermissions,
);
assert.equal(newSessionWithTitle.ok, true);
assert.equal(newSessionWithTitle.message.title, '修复 PDF 编辑权限');
assert.equal(
  validatePanelMessage(
    {
      source: 'agent-panel',
      version: 1,
      type: 'newSession',
      text: '/implement 01',
      title: '',
    },
    allPermissions,
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    {
      source: 'agent-panel',
      version: 1,
      type: 'newSession',
      text: '/implement 01',
      title: '\nbad',
    },
    allPermissions,
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'newSession', text: '/implement 01' },
    [],
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'newSession', text: '   ' },
    allPermissions,
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'openFile', path: 'a.md' },
    allPermissions,
  ).ok,
  true,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'openFile', path: '../secret' },
    [],
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'openFile', path: 'a.md' },
    [],
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'revealPath', path: 'a\nb' },
    allPermissions,
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'notify', message: '完成', level: 'error' },
    [],
  ).ok,
  true,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'notify', message: '完成', level: 'loud' },
    [],
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'notify', message: 'x'.repeat(1001) },
    [],
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'close' },
    [],
  ).ok,
  true,
);

const init = buildPanelMessage(
  'init',
  { sessionId: 's1', workspace: 'D:/work', theme: 'dark', locale: 'zh-CN' },
  ['context.read'],
);
assert.equal(init.source, 'agent-host');
assert.equal(init.sessionId, 's1');
assert.equal(init.workspace, 'D:/work');
assert.equal(init.theme, 'dark');
assert.equal(init.pinned, false);
assert.equal(
  buildPanelMessage(
    'init',
    { sessionId: 's1', workspace: 'D:/work', theme: 'dark', locale: 'zh-CN', pinned: true },
    ['context.read'],
  ).pinned,
  true,
);
const noContext = buildPanelMessage(
  'init',
  { sessionId: 's1', workspace: 'D:/work', theme: 'light', locale: 'zh-CN' },
  [],
);
assert.equal(noContext.sessionId, null);
assert.equal(noContext.workspace, '');
assert.equal(buildPanelMessage('theme', { theme: 'dark' }, []).type, 'theme');

const token = validatePanelToken(
  { token: 'tok', url: '/plugin-ui/deck/tok/', expiresIn: 3600 },
  'deck',
  'http://127.0.0.1:8787/plugin-ui/agent/x/',
);
assert.equal(token.token, 'tok');
assert.equal(token.baseUrl, 'http://127.0.0.1:8787/plugin-ui/deck/tok/');
for (const bad of [
  { token: 'tok', url: '/plugin-ui/other/tok/', expiresIn: 3600 },
  { token: 'other', url: '/plugin-ui/deck/tok/', expiresIn: 3600 },
  { token: 'tok', url: 'https://evil.test/plugin-ui/deck/tok/', expiresIn: 3600 },
  { token: 'tok', url: '/plugin-ui/deck/tok/?x=1', expiresIn: 3600 },
  { token: 'tok', url: '/plugin-ui/deck/tok/', expiresIn: 0 },
  { token: '', url: '/plugin-ui/deck/tok/', expiresIn: 3600 },
]) {
  assert.throws(
    () => validatePanelToken(bad, 'deck', 'http://127.0.0.1:8787/'),
    undefined,
    JSON.stringify(bad),
  );
}
assert.equal(
  resolvePanelEntryUrl('panel.html', 'http://127.0.0.1:8787/plugin-ui/deck/tok/'),
  'http://127.0.0.1:8787/plugin-ui/deck/tok/panel.html',
);
assert.throws(() =>
  resolvePanelEntryUrl('../other/x.html', 'http://127.0.0.1:8787/plugin-ui/deck/tok/'),
);
assert.throws(() =>
  resolvePanelEntryUrl('https://evil.test/x.html', 'http://127.0.0.1:8787/plugin-ui/deck/tok/'),
);
assert.equal(panelPlacement('sidebar'), 'sidebar');
assert.equal(panelPlacement('composer'), 'composer');
assert.equal(panelPlacement('bogus'), 'topbar');
const summary = validatePanelMessage(
  {
    source: 'agent-panel',
    version: 1,
    type: 'summary',
    items: [
      { id: 'takeable', label: '可接', count: 3, tone: 'green', icon: 'target', action: { type: 'filter', filter: 'takeable', label: '' } },
      { id: 'fixate', label: '沉淀', tone: 'purple', icon: 'note', action: { type: 'insertPrompt', text: '沉淀一下' } },
    ],
  },
  allPermissions,
);
assert.equal(summary.ok, true);
assert.equal(summary.message.items[0].count, 3);
assert.equal(summary.message.items[0].action.filter, 'takeable');
const triageSummary = validatePanelMessage(
  {
    source: 'agent-panel',
    version: 1,
    type: 'summary',
    items: [
      {
        id: 'triage',
        label: '诊断',
        count: 9,
        tone: 'amber',
        icon: 'search',
        action: { type: 'filter', filter: 'triage', label: '' },
      },
    ],
  },
  allPermissions,
);
assert.equal(triageSummary.ok, true);
assert.equal(triageSummary.message.items[0].action.filter, 'triage');
const triageInit = buildPanelMessage(
  'init',
  { sessionId: 's1', workspace: 'D:/work', filter: { group: 'triage', label: '' } },
  allPermissions,
);
assert.deepEqual(triageInit.filter, { group: 'triage', label: '' });
const envSummary = validatePanelMessage(
  {
    source: 'agent-panel',
    version: 1,
    type: 'summary',
    items: [
      {
        id: 'environment',
        label: '环境配置',
        tone: 'gray',
        icon: 'settings',
        action: { type: 'open', view: 'environment' },
      },
    ],
  },
  allPermissions,
);
assert.equal(envSummary.ok, true);
assert.deepEqual(envSummary.message.items[0].action, { type: 'open', view: 'environment' });
assert.equal(
  validatePanelMessage(
    {
      source: 'agent-panel',
      version: 1,
      type: 'summary',
      items: [{ id: 'environment', action: { type: 'open', view: '' } }],
    },
    allPermissions,
  ).ok,
  false,
);
const envInit = buildPanelMessage(
  'init',
  { sessionId: 's1', workspace: 'D:/work', view: 'environment' },
  allPermissions,
);
assert.equal(envInit.view, 'environment');

const panelOpen = validatePanelMessage(
  {
    source: 'agent-panel',
    version: 1,
    type: 'openFile',
    path: 'D:/repo/.scratch/a/spec.md',
    workspace: 'D:/repo',
  },
  allPermissions,
);
assert.equal(panelOpen.ok, true);
assert.equal(panelOpen.message.workspace, 'D:/repo');
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'openFile', path: 'a.md', workspace: '' },
    allPermissions,
  ).ok,
  true,
);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'summary', items: [] },
    [],
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    {
      source: 'agent-panel',
      version: 1,
      type: 'summary',
      items: [{ id: 'bug', count: -1 }],
    },
    allPermissions,
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage(
    {
      source: 'agent-panel',
      version: 1,
      type: 'summary',
      items: [{ id: 'bug', action: { type: 'filter', filter: 'bogus' } }],
    },
    allPermissions,
  ).ok,
  false,
);

const pinOn = validatePanelMessage(
  { source: 'agent-panel', version: 1, type: 'pin', pinned: true },
  [],
);
assert.equal(pinOn.ok, true);
assert.equal(pinOn.message.pinned, true);
assert.equal(
  validatePanelMessage(
    { source: 'agent-panel', version: 1, type: 'pin', pinned: 'yes' },
    [],
  ).ok,
  false,
);
assert.equal(
  validatePanelMessage({ source: 'agent-panel', version: 1, type: 'pin' }, []).ok,
  false,
);

console.log('panel bridge tests passed');
