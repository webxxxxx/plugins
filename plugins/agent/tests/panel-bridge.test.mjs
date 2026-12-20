// 面板消息桥纯协议单测：不依赖浏览器。
import assert from 'node:assert/strict';
import {
  PANEL_PROTOCOL_VERSION,
  buildPanelMessage,
  panelPlacement,
  resolvePanelEntryUrl,
  validatePanelMessage,
  validatePanelToken,
} from '../package/payload/web/agent-panel-bridge.js';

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

console.log('panel bridge tests passed');
