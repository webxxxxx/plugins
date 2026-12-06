// The store page honours the host's 「手动选择安装位置」 switch (plugins #61).
//
//   node plugins/store-ui/tests/manual-root.mjs
//
// The console's 可安装 list asks in plugin-manager (#661); this is the same rule
// in the page the store ships. The page used to always let the host decide, so a
// host with two plugin roots and the switch on got no question at all. These
// checks read the real page: the picker reads `/api/v1/disk`, a fresh install
// sends the chosen root, an upgrade never asks (the host keeps the recorded
// root), and the 507 retry reuses the root the operator picked.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const page = readFileSync(join(here, '..', 'package', 'payload', 'web', 'index.html'), 'utf8');
const css = page.split('<style>')[1].split('</style>')[0];
const body = page.split('<script type="module">')[1].split('</script>')[0];

let failures = 0;
function check(name, condition, detail) {
  if (condition) {
    console.log('ok   ' + name);
  } else {
    failures += 1;
    console.log('FAIL ' + name + (detail === undefined ? '' : ': ' + JSON.stringify(detail)));
  }
}

// -- the page structure -----------------------------------------------------

const askStart = body.indexOf('  async function askInstallRoot(entry) {');
const askEnd = body.indexOf('  function hostJobState(job)', askStart);
if (askStart < 0 || askEnd < 0) throw new Error('page markers moved: askInstallRoot');
const askSource = body.slice(askStart, askEnd);

check('the picker asks the host for the roots', askSource.includes("fetch('/api/v1/disk'"));
check(
  'the picker only appears when the switch is on and roots > 1',
  askSource.includes('disk.manualInstallRoot') && askSource.includes('roots.length < 2'),
);
check('an installed plugin is an upgrade, not a question', askSource.includes('state.installed.has('));
check(
  'the picker preselects the host\'s own choice',
  askSource.includes('root.freeBytes < best.freeBytes'),
);
check('the picker lists one row per root', askSource.includes("label.className = 'root-row'"));
check('cancelling returns null', askSource.includes('finish(null)'));
check(
  'the root rows have their own styles',
  /\.root-list\s*\{[^}]*flex-direction:\s*column/.test(css) && /\.root-row-path\s*\{/.test(css),
);

const startAt = body.indexOf('  async function startInstall(entry, root) {');
const startEnd = body.indexOf('  /// 新装一个包时装到哪个根', startAt);
if (startAt < 0 || startEnd < 0) throw new Error('page markers moved: startInstall');
const startSource = body.slice(startAt, startEnd);

check('a fresh install asks before it posts', startSource.includes('await askInstallRoot(entry)'));
check('the chosen root reaches the install request', startSource.includes('if (root) body.root = root;'));
check('the 507 dialog keeps the chosen root', startSource.includes('hostSpaceRefusal(response, entry, root)'));
check(
  'the uninstall-and-retry offer reuses the root',
  /startInstall\(entry, root\)/.test(body.slice(body.indexOf('async function hostSpaceRefusal('))),
);

// -- run the real startInstall with stubs -----------------------------------

function installer(askRoot, installedIds, extra) {
  const wanted = Object.assign({
    state: { job: null, selfId: null, installed: new Set(installedIds) },
    selfConfirm: null,
    calls: [],
    notices: [],
  }, extra || {});
  // `askInstallRoot` only reads `state.installed`, so a Set is enough here.
  wanted.state.installed.has = (id) => installedIds.includes(id);
  const { startInstall } = new Function(
    'state',
    'selfConfirm',
    'clearNotice',
    'showNotice',
    'render',
    'askInstallRoot',
    'fetch',
    'hostSpaceRefusal',
    'responseError',
    'updateJob',
    'hostJobState',
    'startHostPoll',
    startSource + '\nreturn { startInstall };',
  )(
    wanted.state,
    wanted.selfConfirm,
    () => {},
    (text, tone) => { wanted.notices.push([tone, text]); },
    () => {},
    askRoot,
    async (url, options) => {
      wanted.calls.push({ url: url, body: options && options.body ? JSON.parse(options.body) : null });
      return { status: 202, ok: true, json: async () => ({ job: { job: 'job-1' } }) };
    },
    async () => { wanted.spaceRefusal = true; },
    async (response) => 'http ' + response.status,
    () => {},
    (job) => job,
    () => {},
  );
  wanted.startInstall = startInstall;
  return wanted;
}

const entry = {
  id: 'demo',
  name: 'demo',
  version: '1.0.0',
  platform: 'x86_64-pc-windows-msvc',
  size_bytes: 1024,
};

// The real `askInstallRoot` answers "no question" before it touches the DOM, so
// these three cases run without a fake document.
function asker(installedIds, disk) {
  const calls = [];
  const ask = new Function(
    'state',
    'fetch',
    'document',
    'fmtBytes',
    askSource + '\nreturn askInstallRoot;',
  )(
    { installed: { has: (id) => installedIds.includes(id) } },
    async (url) => {
      calls.push(url);
      return { ok: true, json: async () => disk };
    },
    undefined,
    (n) => n + ' B',
  );
  return { ask, calls };
}

const upgraded = asker(['demo'], { manualInstallRoot: true, roots: [{ root: '/a' }, { root: '/b' }] });
check(
  'an upgrade never asks the operator',
  (await upgraded.ask(entry)) === undefined && upgraded.calls.length === 0,
  upgraded.calls,
);

const switchedOff = asker([], { manualInstallRoot: false, roots: [{ root: '/a' }, { root: '/b' }] });
check('the switch off means the host picks', (await switchedOff.ask(entry)) === undefined);
check('the picker reads /api/v1/disk first', switchedOff.calls[0] === '/api/v1/disk', switchedOff.calls);

const oneRoot = asker([], { manualInstallRoot: true, roots: [{ root: '/a' }] });
check('one root means the host picks', (await oneRoot.ask(entry)) === undefined);

let asked = 0;
let seen = installer(async () => { asked += 1; return '/root2'; }, []);
await seen.startInstall(entry);
check('a fresh install asks exactly once', asked === 1, asked);
check(
  'a fresh install posts the chosen root',
  seen.calls.length === 1 && seen.calls[0].url === '/api/v1/installs' && seen.calls[0].body.root === '/root2',
  seen.calls,
);

asked = 0;
let auto = installer(async () => { asked += 1; return undefined; }, []);
await auto.startInstall(entry);
check('without a question the host still picks', asked === 1 && !('root' in auto.calls[0].body), auto.calls[0].body);

asked = 0;
let cancelled = installer(async () => { asked += 1; return null; }, []);
await cancelled.startInstall(entry);
check('cancelling posts nothing', asked === 1 && cancelled.calls.length === 0, cancelled.calls);
check('cancelling is not an error', cancelled.notices.length === 0, cancelled.notices);

let upgrade = installer(async () => undefined, ['demo']);
await upgrade.startInstall(entry);
check('an upgrade posts no root', !('root' in upgrade.calls[0].body), upgrade.calls[0].body);

if (failures) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('manual-root: ok');
