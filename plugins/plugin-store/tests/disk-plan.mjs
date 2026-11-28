// The store's pre-flight decision, checked against the real page source.
//
//   node plugins/plugin-store/tests/disk-plan.mjs
//
// `diskPlan`/`spacePlan`/`placePlan`/`rootRows` live inside the page's module
// script, so this harness extracts them and runs them with a stubbed `fetch`,
// `askToUninstall` and `askForRoot`. If the page is restructured and the markers
// move, the extraction throws instead of silently testing nothing.
//
// Two decisions, in order:
//
//   space (#19) — a fresh install proceeds when *any* root fits (the host picks
//   the smallest that fits); an upgrade only needs room for the new copy (the
//   old copy is already counted as used), so `free >= new` proceeds. Below
//   that, uninstalling frees the old copy, so the dialog is worth asking only
//   while `free + old >= new`; anything below that is a plain refusal.
//
//   transfer — the package is downloaded into the store's own root and then
//   copied into the host's temp volume unless the two are one filesystem, so
//   the pre-flight also needs `size` free on both (#22). `volume`/`tempVolume`
//   are the host's ids; an older host without them gets the download check
//   only.
//
//   place (#299) — with `manualInstallRoot` on and more than one root the
//   operator picks the root, pre-selected with the one the host would have
//   taken: the recorded root for an installed plugin, else the smallest
//   measured root that fits. Off, a single root, or an older host without the
//   flag keeps the old behaviour: no dialog and no `root` in the request.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const page = readFileSync(join(here, '..', 'package', 'payload', 'web', 'index.html'), 'utf8');
const body = page.split('<script type="module">')[1].split('</script>')[0];
const extract = (start, end) => {
  const from = body.indexOf(start);
  const to = body.indexOf(end, from);
  if (from < 0 || to < 0) throw new Error('page markers moved: ' + start);
  return body.slice(from, to);
};
const fmtBytes = /  function fmtBytes\(value\) \{[\s\S]*?\n  \}\n/.exec(body);
if (!fmtBytes) throw new Error('page markers moved: fmtBytes');
// The place decision and the dialog itself sit on opposite sides of this
// marker: `askForRoot` reaches for the DOM, so it stays outside the extracted
// region and is injected below.
const decisionSource = extract('  async function diskPlan', '  // The dialog copy');

let current = { roots: [] };
let pageHooks = { uninstall: [], roots: [] };
const rootChoice = new Map();
const storeState = { selfId: 'plugin-store' };
const installedDirs = new Map();
let rootRows;

const factory = new Function(
  'askToUninstall',
  'askForRoot',
  'rootChoice',
  'state',
  'installedDirs',
  fmtBytes[0].replace(/^  /gm, '') + '\n' + decisionSource + '\nreturn { diskPlan, rootRows };',
);
const { diskPlan, ...rest } = factory(
  async (id, size, free, installed) => {
    pageHooks.uninstall.push({ id, size, free, installed });
    return { proceed: true, uninstall: id };
  },
  async (id, roots, size) => {
    // What the picker's confirm button would send: the pre-selected row.
    const { rows, chosen } = rootRows(roots, id, size);
    pageHooks.roots.push({ id, size, chosen, rows });
    return chosen ? { root: chosen } : { cancelled: true };
  },
  rootChoice,
  storeState,
  installedDirs,
);
rootRows = rest.rootRows;

// `fetch` answers `/api/v1/disk`; everything else is a bug in the page.
globalThis.fetch = async (url) => {
  const target = new URL('http://host' + url);
  if (target.pathname !== '/api/v1/disk') throw new Error('unexpected fetch: ' + url);
  return { ok: true, json: async () => current };
};

const root = (path, freeBytes, extra) => Object.assign({ root: path, freeBytes, default: path === '/data', plugins: 0 }, extra || {});
const holder = (path, freeBytes, bytes, extra) =>
  root(path, freeBytes, Object.assign({ plugins: 1, plugin: { id: 'hysteria', version: '1.0.0', bytes } }, extra || {}));
// A row the host measured and named a volume for (#314).
const volumeRoot = (path, freeBytes, volume) => root(path, freeBytes, { volume });
const volumeHolder = (path, freeBytes, bytes, volume) => holder(path, freeBytes, bytes, { volume });
// The store itself lives in a root; `/data` unless a case says otherwise.
const storeOn = (path) => ({ ownDir: path + '/plugin-store' });
const on = (roots) => ({ manualInstallRoot: true, roots });
const off = (roots) => ({ manualInstallRoot: false, roots });

const size = 15_700_000;
const cases = [
  // --- space only: no switch in the answer, so the host picks the root ---
  ['fresh install, the only root fits', { roots: [root('/data', 20_000_000)] }, 'proceed', null],
  ['fresh install: the target root fits and so does the download volume',
    { roots: [root('/data', 4_000_000), root('/sd', 200_000_000)] }, 'proceed', null, storeOn('/sd')],
  ['fresh install, nowhere fits', { roots: [root('/data', 4_000_000), root('/sd', 8_000_000)] }, 'too-small', null, storeOn('/sd')],
  ['upgrade on the device: old 15.7 MiB, 17.5 MiB free', { roots: [holder('/data', 17_500_000, 15_700_000)] }, 'proceed', null],
  ['upgrade with room for the new copy', { roots: [holder('/sd', 40_000_000, 15_700_000)] }, 'proceed', null, storeOn('/sd')],
  ['upgrade with free >= new but below new + old', { roots: [holder('/data', 16_000_000, 15_700_000)] }, 'proceed', null],
  ['upgrade where only uninstalling makes room', { roots: [holder('/data', 10_000_000, 15_700_000)] }, 'ask', null],
  ['upgrade where even uninstalling does not free enough', { roots: [holder('/data', 1_000_000, 1_000_000)] }, 'too-small', null],
  ['a root the host cannot measure is not a blocker', { roots: [holder('/data', 0, 15_700_000)] }, 'proceed', null],
  ['a host without the route is not a blocker', null, 'proceed', null],

  // --- the two volumes the package passes through (#22) ---
  ['the download volume needs the package, not just the target root',
    { roots: [root('/data', 4_000_000), root('/sd', 200_000_000)] }, 'too-small', null],
  ['a hand-off across volumes needs the temp volume too',
    { roots: [volumeRoot('/sd', 200_000_000, 'sd'), volumeRoot('/data', 100_000_000, 'data')], tempVolume: 'data', tempFreeBytes: 2_000_000 },
    'too-small', null, storeOn('/sd')],
  ['a hand-off across volumes proceeds when temp has the package',
    { roots: [volumeRoot('/sd', 200_000_000, 'sd'), volumeRoot('/data', 100_000_000, 'data')], tempVolume: 'data', tempFreeBytes: 20_000_000 },
    'proceed', null, storeOn('/sd')],
  ['one volume means the hand-off copies nothing',
    { roots: [volumeRoot('/sd', 200_000_000, 'sd')], tempVolume: 'sd', tempFreeBytes: 1 },
    'proceed', null, storeOn('/sd')],
  ['an uninstall frees the temp volume before the copy',
    { roots: [volumeHolder('/data', 2_000_000, 20_000_000, 'data'), volumeRoot('/sd', 200_000_000, 'sd')], tempVolume: 'data', tempFreeBytes: 2_000_000 },
    'ask', null, storeOn('/sd')],
  ["an unknown store root is not guessed at", { roots: [root('/data', 200_000_000)] }, 'proceed', null, storeOn('/nowhere')],

  // --- switch on/off (#299) ---
  ['switch off: two roots and the host picks', off([root('/data', 4_000_000), root('/sd', 200_000_000)]), 'proceed', null, storeOn('/sd')],
  ['switch on: one root has nothing to choose', on([root('/data', 200_000_000)]), 'proceed', null],
  ['switch on: the smallest root that fits is pre-selected', on([root('/data', 4_000_000), root('/sd', 200_000_000)]), 'proceed', '/sd', storeOn('/sd')],
  ['switch on: the smaller of two fitting roots wins', on([root('/data', 20_000_000), root('/sd', 200_000_000)]), 'proceed', '/data'],
  ['switch on: an upgrade stays on the recorded root', on([holder('/sd', 200_000_000, 15_700_000), root('/data', 200_000_000)]), 'proceed', '/sd'],
  ['switch on: an unmounted root is shown, never chosen', on([root('/sd', null), root('/data', 200_000_000)]), 'proceed', '/data'],
  ['switch on: nowhere fits is still the space refusal', on([root('/data', 4_000_000), root('/sd', 8_000_000)]), 'too-small', null, storeOn('/sd')],
  ['switch on: an upgrade that must uninstall first asks no root', on([holder('/data', 10_000_000, 15_700_000)]), 'ask', null],
];

let failed = 0;
for (const [name, facts, want, wantRoot, opts] of cases) {
  pageHooks = { uninstall: [], roots: [] };
  rootChoice.clear();
  current = facts;
  installedDirs.clear();
  installedDirs.set('plugin-store', (opts && opts.ownDir) || '/data/plugins/plugin-store');
  if (facts === null) {
    globalThis.fetch = async () => ({ ok: false, status: 404 });
  } else {
    globalThis.fetch = async () => ({ ok: true, json: async () => current });
  }
  let got;
  let plan = null;
  try {
    plan = await diskPlan('hysteria', size);
    got = plan.uninstall ? 'ask' : plan.cancelled ? 'cancelled' : 'proceed';
  } catch (error) {
    // Only the page's own refusal may be swallowed here. Any other throw is a
    // bug in the page and must fail the run, not masquerade as "too small".
    if (!String(error && error.message).includes('空间不够')) {
      throw new Error(name + ': unexpected failure: ' + (error && error.message ? error.message : error));
    }
    got = 'too-small';
  }
  const problems = [];
  if (got !== want) problems.push('wanted ' + want + ', got ' + got);
  if (plan && (plan.root || null) !== wantRoot) {
    problems.push('wanted root ' + wantRoot + ', got ' + (plan.root || null));
  }
  // The uninstall dialog needs the old copy's bytes to explain why a package
  // that fits the free space still cannot be installed beside the old one.
  if (want === 'ask') {
    const asked = pageHooks.uninstall[0];
    const held = current.roots.find((row) => row.plugin && row.plugin.id === 'hysteria');
    if (!asked) {
      problems.push('the uninstall dialog was not asked');
    } else if (asked.id !== 'hysteria' || asked.size !== size || asked.free !== held.freeBytes || asked.installed !== held.plugin.bytes) {
      problems.push('the uninstall dialog got ' + JSON.stringify(asked));
    }
  }
  // The picker is asked exactly when the switch is on, there is more than one
  // root, and the space decision let the install through.
  const askedWant = want === 'proceed' && facts && facts.manualInstallRoot && facts.roots.length > 1 ? 1 : 0;
  if (pageHooks.roots.length !== askedWant) {
    problems.push('picker asked ' + pageHooks.roots.length + ' time(s), wanted ' + askedWant);
  }
  if (askedWant === 1 && pageHooks.roots.length === 1) {
    const asked = pageHooks.roots[0];
    if (asked.id !== 'hysteria' || asked.size !== size) {
      problems.push('picker named ' + JSON.stringify({ id: asked.id, size: asked.size }));
    }
    const selected = asked.rows.filter((row) => row.root === asked.chosen);
    if (selected.length !== 1) problems.push('the pre-selected root is not one row');
    // The space dialog belongs to the old decision and never fires here.
    if (pageHooks.uninstall.length !== 0) problems.push('both dialogs were asked');
  }
  if (problems.length === 0) {
    console.log('ok   ' + name + ': ' + want + (wantRoot ? ' → ' + wantRoot : ''));
    continue;
  }
  failed += 1;
  console.log('FAIL ' + name + ': ' + problems.join('; '));
}

// The space dialog has to explain *why* 13.1 MiB free is not enough for a
// 12.2 MiB package: the old copy is still there, so both must fit at once.
// The old text only printed the new size, which read like a false alarm.
{
  const dialogSource = extract('  function askToUninstall', '  function describeRoot');
  const fmt = new Function(fmtBytes[0].replace(/^  /gm, '') + '\nreturn fmtBytes;')();
  const modal = { classList: { hidden: true, add() { this.hidden = true; }, remove() { this.hidden = false; } } };
  const modalText = { textContent: '' };
  const cancel = { onclick: null };
  const exportButton = { onclick: null };
  const uninstall = { onclick: null };
  const askToUninstall = new Function(
    'modal', 'modalText', 'modalCancel', 'modalExport', 'modalUninstall', 'fmtBytes', 'downloadSpk', 'showNotice',
    dialogSource + '\nreturn askToUninstall;',
  )(modal, modalText, cancel, exportButton, uninstall, fmt, async () => {}, () => {});

  const size = 12_800_000; // 12.2 MiB
  const free = 11_800_000; // 11.3 MiB
  const installed = 1_500_000; // 1.4 MiB
  const pending = askToUninstall('meow', size, free, installed);
  const expected = '升级时旧版还在，新版 12.2 MiB 放不进来：现在空闲 11.3 MiB，旧版还占 1.4 MiB，卸载旧版后可用空间约 12.7 MiB，再安装新版；建议先导出备份，如果升级失败，重新上传安装。';
  if (modalText.textContent === expected) {
    console.log('ok   the uninstall dialog explains the new copy does not fit and what uninstalling frees');
  } else {
    failed += 1;
    console.log('FAIL uninstall dialog text: ' + JSON.stringify(modalText.textContent));
  }
  if (modal.classList.hidden === false) {
    console.log('ok   the uninstall dialog opens');
  } else {
    failed += 1;
    console.log('FAIL the uninstall dialog did not open');
  }
  cancel.onclick();
  let answer;
  try {
    answer = await pending;
  } catch (error) {
    answer = { error: String(error) };
  }
  if (answer && answer.cancelled === true && modal.classList.hidden === true) {
    console.log('ok   cancelling the uninstall dialog returns cancelled and closes it');
  } else {
    failed += 1;
    console.log('FAIL cancel answer: ' + JSON.stringify(answer));
  }
}

// The reported case: a 12.2 MiB meow package, 13.1 MiB free and the old copy
// taking ~1 MiB. `freeBytes` already excludes the old copy, so this is an
// ordinary in-place upgrade; the old code compared free with new + old and
// wrongly asked to uninstall.
{
  current = {
    roots: [{
      root: '/data', freeBytes: 13_700_000, default: true, plugins: 1, volume: 'data',
      plugin: { id: 'meow', version: '1.3.13', bytes: 1_100_000 },
    }],
  };
  installedDirs.clear();
  installedDirs.set('plugin-store', '/data/plugins/plugin-store');
  globalThis.fetch = async () => ({ ok: true, json: async () => current });
  const plan = await diskPlan('meow', 12_800_000);
  if (plan.proceed && !plan.uninstall) {
    console.log('ok   a 12.2 MiB upgrade into 13.1 MiB free proceeds without uninstalling');
  } else {
    failed += 1;
    console.log('FAIL user upgrade case: ' + JSON.stringify(plan));
  }
}

// The rows are what the operator reads: a root that cannot take the package
// says why, and an installed plugin's other roots say they would be a second
// copy.
{
  const rows = rootRows([root('/data', 20_000_000), root('/sd', null), root('/tmp', 1_000_000)], '/data', size);
  const reasons = rows.rows.map((row) => row.reason);
  const wanted = ['', '卷没挂上，量不到空间', '放不下这个包'];
  if (JSON.stringify(reasons) === JSON.stringify(wanted) && rows.chosen === '/data') {
    console.log('ok   rootRows: fits, unmounted, too small, and /data is chosen');
  } else {
    failed += 1;
    console.log('FAIL rootRows: ' + JSON.stringify(rows));
  }
  const upgrade = rootRows([holder('/sd', 40_000_000, 1), root('/data', 90_000_000)], 'hysteria', size);
  if (upgrade.chosen === '/sd' && upgrade.rows[1].reason.includes('换根要先卸载')) {
    console.log('ok   rootRows: an upgrade stays on its recorded root');
  } else {
    failed += 1;
    console.log('FAIL rootRows (upgrade): ' + JSON.stringify(upgrade));
  }
}

// #299: one install run asks once. The shelf pre-check and the handoff after the
// download are the same decision, so the second call must reuse the answer
// instead of opening the picker again.
{
  pageHooks = { uninstall: [], roots: [] };
  rootChoice.clear();
  installedDirs.clear();
  installedDirs.set('plugin-store', '/sd/plugins/plugin-store');
  current = on([root('/data', 4_000_000), root('/sd', 200_000_000)]);
  const first = await diskPlan('hysteria', size);
  const second = await diskPlan('hysteria', size);
  if (pageHooks.roots.length === 1 && first.root === '/sd' && second.root === '/sd') {
    console.log('ok   the picker is asked once per install run');
  } else {
    failed += 1;
    console.log('FAIL picker asked ' + pageHooks.roots.length + ' time(s) for one install');
  }
}

// A cancelled picker cancels the install, and nothing is remembered for the
// next attempt.
{
  pageHooks = { uninstall: [], roots: [] };
  rootChoice.clear();
  installedDirs.clear();
  installedDirs.set('plugin-store', '/sd/plugins/plugin-store');
  current = on([root('/data', 4_000_000), root('/sd', 200_000_000)]);
  const cancelling = new Function(
    'askToUninstall',
    'askForRoot',
    'rootChoice',
    'state',
    'installedDirs',
    fmtBytes[0].replace(/^  /gm, '') + '\n' + decisionSource + '\nreturn diskPlan;',
  )(async () => ({ proceed: true }), async () => ({ cancelled: true }), rootChoice, storeState, installedDirs);
  const plan = await cancelling('hysteria', size);
  if (plan.cancelled === true && rootChoice.size === 0) {
    console.log('ok   a cancelled picker cancels the install and is not remembered');
  } else {
    failed += 1;
    console.log('FAIL cancel: ' + JSON.stringify(plan) + ' memo=' + rootChoice.size);
  }
}

// --- the picker itself (#299) ---
// No browser here, so the page's own DOM calls run against a minimal stand-in.
// What matters is what the dialog offers (rows, disabled reasons, the
// pre-selected one) and what it resolves with.
{
  const makeNode = (tag) => {
    const classes = new Set();
    const node = {
      tag,
      children: [],
      text: '',
      value: '',
      type: '',
      name: '',
      checked: false,
      disabled: false,
      onclick: null,
      onchange: null,
      append: (...kids) => node.children.push(...kids),
      classList: {
        add: (name) => classes.add(name),
        remove: (name) => classes.delete(name),
        toggle: (name, force) => (force ? classes.add(name) : classes.delete(name)),
        has: (name) => classes.has(name),
      },
    };
    Object.defineProperty(node, 'className', {
      get: () => [...classes].join(' '),
      set: (value) => {
        classes.clear();
        for (const name of String(value).split(/\s+/)) if (name) classes.add(name);
      },
    });
    Object.defineProperty(node, 'textContent', {
      get: () => node.text,
      set: (value) => {
        node.text = String(value);
        // Clearing the list is how the page empties it before rendering rows.
        if (node.text === '') node.children.length = 0;
      },
    });
    return node;
  };
  const rootList = makeNode('div');
  const rootModal = makeNode('div');
  rootModal.className = 'modal hidden';
  const rootCancel = makeNode('button');
  const rootConfirm = makeNode('button');
  const picker = new Function(
    'document',
    'rootList',
    'rootModal',
    'rootCancel',
    'rootConfirm',
    fmtBytes[0].replace(/^  /gm, '') + '\n' + decisionSource + '\n' +
      extract('  function describeRoot', '  async function downloadSpk') +
      '\nreturn askForRoot;',
  )({ createElement: (tag) => makeNode(tag) }, rootList, rootModal, rootCancel, rootConfirm);

  const problems = [];
  const radioOf = (row) => row.children[0];
  const textOf = (row) => row.children[1].children[0].textContent;
  const metaOf = (row) => row.children[1].children[1].textContent;

  // An upgrade: the recorded root is the only one offered, the others say why.
  const upgradeRows = [holder('/sd', 200_000_000, 15_700_000), root('/data', 200_000_000), root('/tmp', null)];
  const upgradeDialog = picker('hysteria', upgradeRows, size);
  const rows = rootList.children;
  if (rows.length !== 3) problems.push('3 rows, got ' + rows.length);
  if (!radioOf(rows[0]).checked || !rows[0].classList.has('chosen')) {
    problems.push('the recorded root must be pre-selected');
  }
  if (!radioOf(rows[1]).disabled || !rows[1].classList.has('off')) {
    problems.push('a second root of an installed plugin must be disabled');
  }
  if (!metaOf(rows[1]).includes('换根要先卸载')) problems.push('the second root must say why: ' + metaOf(rows[1]));
  if (!radioOf(rows[2]).disabled || !metaOf(rows[2]).includes('换根要先卸载')) {
    problems.push('every other root of an installed plugin must be disabled: ' + metaOf(rows[2]));
  }
  if (textOf(rows[0]) !== '/sd') problems.push('the row must name its root, got ' + textOf(rows[0]));
  if (!metaOf(rows[0]).includes('空闲 ') || !metaOf(rows[0]).includes('已装 1 个插件')) {
    problems.push('the row must show free space and the plugin count: ' + metaOf(rows[0]));
  }
  if (rootModal.classList.has('hidden')) problems.push('the dialog must be shown');
  if (rootConfirm.disabled) problems.push('confirm must be enabled when a root is usable');
  rootConfirm.onclick();
  const upgradeAnswer = await upgradeDialog;
  if (upgradeAnswer.root !== '/sd') problems.push('the upgrade must install on /sd, got ' + upgradeAnswer.root);
  if (!rootModal.classList.has('hidden')) problems.push('the dialog must close');

  // A fresh install: the smallest fitting root is pre-selected, and picking the
  // bigger one changes the answer that goes into the request.
  const freshRows = [
    root('/data', 20_000_000),
    root('/sd', 200_000_000),
    root('/tmp', null),
    root('/tiny', 1_000_000),
  ];
  const freshDialog = picker('hysteria', freshRows, size);
  const fresh = rootList.children;
  if (!radioOf(fresh[0]).checked) problems.push('the smallest fitting root must be pre-selected');
  if (textOf(fresh[0]) !== '/data（默认）') problems.push('the default root must be marked: ' + textOf(fresh[0]));
  if (!radioOf(fresh[2]).disabled || !metaOf(fresh[2]).includes('卷没挂上')) {
    problems.push('an unmounted root must be shown and disabled: ' + metaOf(fresh[2]));
  }
  if (!radioOf(fresh[3]).disabled || !metaOf(fresh[3]).includes('放不下这个包')) {
    problems.push('a root too small for the package must say so: ' + metaOf(fresh[3]));
  }
  radioOf(fresh[1]).checked = true;
  radioOf(fresh[1]).onchange();
  if (!fresh[1].classList.has('chosen') || fresh[0].classList.has('chosen')) {
    problems.push('choosing a row must move the highlight');
  }
  rootConfirm.onclick();
  const freshAnswer = await freshDialog;
  if (freshAnswer.root !== '/sd') problems.push('confirm must return the picked root, got ' + freshAnswer.root);

  // Cancel resolves without a root, and the dialog is hidden again.
  const cancelledDialog = picker('hysteria', freshRows, size);
  rootCancel.onclick();
  const cancelAnswer = await cancelledDialog;
  if (cancelAnswer.cancelled !== true || cancelAnswer.root) {
    problems.push('cancel must resolve { cancelled: true }: ' + JSON.stringify(cancelAnswer));
  }
  if (!rootModal.classList.has('hidden')) problems.push('cancel must close the dialog');

  if (problems.length === 0) {
    console.log('ok   the picker: rows, reasons, pre-selection, confirm and cancel');
  } else {
    failed += 1;
    for (const problem of problems) console.log('FAIL picker: ' + problem);
  }
}

// #19: the space decision only means something after the host's blob is gone,
// and no failure before the POST may leave that blob behind. Both are ordering
// facts in the page source, so pin them here instead of trusting a review.
const handoff = extract('  async function handoff(job)', '  // The host serves this page itself');
const start = extract('  async function startInstall(entry)', '  function updateJob(job)');
const order = (source, first, second, what) => {
  const a = source.indexOf(first);
  const b = source.indexOf(second);
  if (a < 0 || b < 0 || a > b) {
    failed += 1;
    console.log('FAIL ' + what);
    return false;
  }
  return true;
};
order(handoff, 'await releaseBlob(blobId);', 'await diskPlan(', 'the host blob must be released before the space check');
order(start, 'await diskPlan(', "await call('install'", 'the space check must run before the download starts');
if (!/finally \{[\s\S]*releaseBlob\(blobId\)/.test(handoff)) {
  failed += 1;
  console.log('FAIL every failure before the POST must release the blob in a finally block');
}
if (!/releaseBlob\(blobId\);\s*\n\s*blobId = null;/.test(handoff)) {
  failed += 1;
  console.log('FAIL the released blob must be forgotten so the finally does not delete twice');
}
// #299: the POST must carry the picked root, and the per-install answer must
// not outlive the attempt.
if (!/strategy=replace'[\s\S]{0,160}plan\.root \? '&root=' \+ encodeURIComponent\(plan\.root\)/.test(handoff)) {
  failed += 1;
  console.log('FAIL the install request must carry the root the operator picked');
}
if (!/rootChoice\.delete\(job\.name\)/.test(handoff)) {
  failed += 1;
  console.log('FAIL the picked root must be forgotten when the attempt ends');
}

// #21: the failure text must be the plugin's own, and a failure the host
// contradicts is the success it is.
{
  const problems = [];
  if (!/if \(prepared\.isError\) throw new Error\(prepared\.text/.test(handoff)) {
    problems.push("the plugin's own reason must be thrown, not swallowed by the blob check");
  }
  if (!/没有返回安装包 blob；插件说/.test(handoff)) {
    problems.push('the missing-blob error must carry what the plugin said');
  }
  const catchAt = handoff.indexOf("showNotice('安装失败：'");
  const askAt = handoff.indexOf('await alreadyInstalled(job)');
  if (catchAt < 0 || askAt < 0 || askAt > catchAt) {
    problems.push('the host must be asked before a failure is reported');
  }
  if (!/if \(isSelf && posted\)/.test(handoff) || !/await restartSelf\(landed\)/.test(handoff)) {
    problems.push('a self-upgrade that already landed must hand over to the new process');
  }

  const helper = extract('  async function alreadyInstalled', '  // Use the same install API');
  const alreadyInstalled = new Function('return ' + helper.replace(/^  /gm, ''))();
  const answers = [
    [{ id: 'hysteria', version: '1.1.0', state: 'running' }, '1.1.0', true],
    [{ id: 'hysteria', version: '1.0.0', state: 'running' }, '1.1.0', false],
    [{ id: 'meow', version: '1.1.0', state: 'running' }, '1.1.0', false],
  ];
  for (const [service, version, want] of answers) {
    globalThis.fetch = async () => ({ ok: true, json: async () => ({ services: [service] }) });
    const got = await alreadyInstalled({ name: 'hysteria', version });
    if (Boolean(got) !== want) {
      problems.push('alreadyInstalled(' + version + ' against ' + service.id + '@' + service.version + ') = ' + JSON.stringify(got));
    }
  }
  globalThis.fetch = async () => ({ ok: false, status: 500 });
  if ((await alreadyInstalled({ name: 'hysteria', version: '1.1.0' })) !== null) {
    problems.push('an unusable answer must not be read as installed');
  }

  if (problems.length === 0) {
    console.log('ok   a landed install is not reported as a failure');
  } else {
    failed += 1;
    for (const problem of problems) console.log('FAIL blob error: ' + problem);
  }
}

process.exit(failed ? 1 : 0);
