// Dialog layout checks for the real store page.
//
//   node plugins/plugin-store/tests/dialog-layout.mjs
//
// Two things went wrong when the list grew long: the install progress card sat
// after the table, so it scrolled out of sight, and the detail dialog's close
// button scrolled away with the README. The progress card is now a centered
// modal and the detail header (including the X) is outside the scrolling area.
// Collapsing the progress dialog also used to lose it; a fixed button in the
// corner now reopens it while the job keeps running. The publisher line also
// dropped its signing-key details; these checks read the real page and run
// `updateJob` with stubbed nodes.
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

const start = body.indexOf('  function jobPercent(job)');
const end = body.indexOf('  async function responseError(', start);
if (start < 0 || end < 0) throw new Error('page markers moved: job progress');
const updateSource = body.slice(start, end);

const PHASE = { queued: '排队中', downloading: '下载中', ready: '已下载', installing: '安装中', done: '完成', error: '失败' };

function node() {
  return {
    className: '',
    textContent: '',
    style: {},
    disabled: false,
    title: '',
    classList: {
      hidden: false,
      add(name) { if (name === 'hidden') this.hidden = true; },
      remove(name) { if (name === 'hidden') this.hidden = false; },
      contains(name) { return name === 'hidden' ? this.hidden : false; },
      toggle(name, force) { if (name === 'hidden') this.hidden = force === undefined ? !this.hidden : Boolean(force); },
    },
  };
}

function updater(hiddenFor = null) {
  const nodes = {
    jobModal: node(),
    jobPanel: node(),
    jobDelete: node(),
    jobTitle: node(),
    jobMessage: node(),
    jobBar: node(),
    jobReopen: node(),
    jobReopenLabel: node(),
  };
  // The dialog and the reopen button both start hidden in the real markup.
  nodes.jobModal.classList.add('hidden');
  nodes.jobReopen.classList.add('hidden');
  const state = { job: null };
  // `updateJob` also refreshes the header action of an open detail; that path
  // needs the detail DOM, so this harness only counts the calls.
  const synced = { count: 0 };
  const { updateJob } = new Function(
    'state',
    'hideJobFor',
    'jobModal',
    'jobPanel',
    'jobDelete',
    'jobTitle',
    'jobMessage',
    'jobBar',
    'jobReopen',
    'jobReopenLabel',
    'PHASE',
    'fmtBytes',
    'syncDetailAction',
    updateSource + '\nreturn { updateJob, jobPercent };',
  )(
    state,
    hiddenFor,
    nodes.jobModal,
    nodes.jobPanel,
    nodes.jobDelete,
    nodes.jobTitle,
    nodes.jobMessage,
    nodes.jobBar,
    nodes.jobReopen,
    nodes.jobReopenLabel,
    PHASE,
    (n) => n + ' B',
    () => { synced.count += 1; },
  );
  return { updateJob, nodes, state, synced };
}

// -- the page structure -----------------------------------------------------

const modalRule = css.match(/\.modal\s*\{([^}]*)\}/);
check('the modal layer exists', Boolean(modalRule));
check('the modal layer covers the viewport', /position:\s*fixed/.test(modalRule ? modalRule[1] : '') && /inset:\s*0/.test(modalRule ? modalRule[1] : ''));
check(
  'the modal layer centers its card',
  /display:\s*flex/.test(modalRule ? modalRule[1] : '') &&
    /align-items:\s*center/.test(modalRule ? modalRule[1] : '') &&
    /justify-content:\s*center/.test(modalRule ? modalRule[1] : ''),
);

const jobModalAt = page.indexOf('<div id="jobmodal"');
const jobAt = page.indexOf('<section id="job"');
const jobEnd = page.indexOf('</section>', jobAt);
check('the progress card is inside the modal layer', jobModalAt >= 0 && jobAt > jobModalAt && jobEnd > jobAt);
check('the progress card is not in the table flow', page.indexOf('<section id="job" class="job hidden"') < 0);
check('the job dialog is toggled, not the card', body.includes("jobModal.classList.remove('hidden')"));
check('收起 hides the job dialog', body.includes("jobModal.classList.add('hidden')"));
const reopenAt = page.indexOf('<button id="jobreopen"');
check('收起 leaves a reopen button', reopenAt > jobEnd && page.indexOf('class="job-reopen hidden"', reopenAt) > reopenAt);
const reopenRule = css.match(/\.job-reopen\s*\{([^}]*)\}/);
check(
  'the reopen button is fixed at the bottom right',
  /position:\s*fixed/.test(reopenRule ? reopenRule[1] : '') &&
    /right:\s*18px/.test(reopenRule ? reopenRule[1] : '') &&
    /bottom:\s*18px/.test(reopenRule ? reopenRule[1] : ''),
);
check('reopening clears the collapse flag', body.includes('hideJobFor = null;'));

const detailHeadAt = page.indexOf('<div class="detail-head">');
const detailCloseAt = page.indexOf('id="detailclose"');
const detailScrollAt = page.indexOf('<div class="detail-scroll"');
check('the detail header comes before the scrolling area', detailHeadAt >= 0 && detailHeadAt < detailScrollAt);
check('the detail close button is in that header', detailCloseAt > detailHeadAt && detailCloseAt < detailScrollAt);
const detailCardRule = css.match(/\.detail-card\s*\{([^}]*)\}/);
const detailScrollRule = css.match(/\.detail-scroll\s*\{([^}]*)\}/);
check('the detail card does not scroll as a whole', /overflow:\s*hidden/.test(detailCardRule ? detailCardRule[1] : ''));
check('only the detail body scrolls', /overflow-y:\s*auto/.test(detailScrollRule ? detailScrollRule[1] : ''));
check('opening a detail starts at the top', body.includes('detailScroll.scrollTop = 0'));

// The README is lazy (#431): the dialog paints catalog data, and only the
// closed 详细说明 row asks the store for `detail`. A regression that fetches
// on open is invisible in a fast local test, so pin the shape here.
const openStart = body.indexOf('  function openDetail(');
const resetAt = body.indexOf('  function resetDetailMore(', openStart);
const openSource = body.slice(openStart, resetAt);
check('opening a detail does not fetch the README', openStart >= 0 && resetAt > openStart && !openSource.includes("call('detail'"));
const loadStart = body.indexOf('  function loadDetailMore(');
const skeletonAt = body.indexOf('  function detailMoreSkeleton(', loadStart);
const loadSource = body.slice(loadStart, skeletonAt);
// The changelog is the console's second closed row: same shape, same lazy
// rule, and it sits under the README (#449).
check(
  'the changelog row sits under the README row',
  page.indexOf('id="detailchangelog"') > page.indexOf('id="detailmore"'),
);
check(
  'the changelog toggle is a collapsed, described button',
  /id="detailchangelogtoggle"[^>]*aria-expanded="false"/.test(page) &&
    /aria-controls="detailchangelogbody"/.test(page) &&
    page.includes('id="detailchangelogbody" hidden'),
);
check(
  'opening a detail does not fetch the changelog',
  !openSource.includes("call('changelog'"),
);
check(
  'a failed changelog says one sentence and offers a retry',
  body.includes("console.warn('更新日志加载失败：' + message)") &&
    body.includes("'更新日志加载失败，请稍后再试'") &&
    !body.includes("detailMoreNote('更新日志加载失败：'") &&
    !body.includes("text('更新日志加载失败：' + message)") &&
    body.includes("retry.onclick = () => {") &&
    body.includes('loadDetailChangelog();'),
);

check(
  'the changelog is fetched only from its closed row',
  body.slice(body.indexOf('  function loadDetailChangelog(')).includes("call('changelog'"),
);

check('the README is fetched only from the closed row', loadStart >= 0 && skeletonAt > loadStart && loadSource.includes("call('detail'"));
check('the README toggle is a collapsed, described button',
  /id="detailmoretoggle"[^>]*aria-expanded="false"/.test(page) &&
    /aria-controls="detailmorebody"/.test(page));
const moreAt = page.indexOf('<section class="detail-more"');
check('the README row sits inside the scrolling detail', moreAt > detailScrollAt && moreAt < page.indexOf('id="detailmorebody"'));
check('the README body starts hidden', /id="detailmorebody"[^>]*hidden/.test(page));
check('the README is cached per release',
  loadSource.includes('detailCache.get(detailMoreKey)') && loadSource.includes('detailCache.set(key, result)'));
check('a failed README stays inline with a retry', loadSource.includes("retry.textContent = '重试'"));
const moreRule = css.match(/\.detail-more\s*\{([^}]*)\}/);
check('the README row uses the page background', /background:\s*var\(--bg\)/.test(moreRule ? moreRule[1] : ''));
const moreBodyRule = css.match(/\.detail-more-body\s*\{([^}]*)\}/);
check('the expanded README is separated from the row', /border-top:\s*1px solid var\(--line\)/.test(moreBodyRule ? moreBodyRule[1] : ''));
check('the README shrinks on reduced motion', /prefers-reduced-motion[\s\S]{0,120}\.detail-more-line/.test(css));

// -- the rendered dialog ----------------------------------------------------

const idle = updater();
idle.updateJob(null);
check('no job hides the dialog', idle.nodes.jobModal.classList.hidden);
check('a job update refreshes the detail header action', idle.synced.count > 0);
check('no job hides the reopen button', idle.nodes.jobReopen.classList.hidden);
check('no job clears the card state', idle.nodes.jobPanel.className === 'job');

const running = updater();
running.updateJob({ id: 'j1', name: 'meow', version: '1.0.0', phase: 'downloading', total: 1000, downloaded: 400, message: '正在下载' });
check('a running job opens the dialog', !running.nodes.jobModal.classList.hidden);
check('the reopen button stays away while the dialog is open', running.nodes.jobReopen.classList.hidden);
check('a running job keeps the plain card style', running.nodes.jobPanel.className === 'job');
check('the phase and package are in the title', running.nodes.jobTitle.textContent === '下载中 · meow 1.0.0');
check('the byte counter is in the message', running.nodes.jobMessage.textContent.includes('400 B / 1000 B'));
check('the bar follows the download', running.nodes.jobBar.style.width === '40%');
check('a downloading job can be deleted', !running.nodes.jobDelete.classList.hidden);

const installing = updater();
installing.updateJob({ id: 'j1', name: 'meow', version: '1.0.0', phase: 'installing', total: 1000, downloaded: 1000 });
check('an installing job stays visible', !installing.nodes.jobModal.classList.hidden);
check('an installing job cannot be deleted', installing.nodes.jobDelete.classList.hidden);
check('the bar is full while installing', installing.nodes.jobBar.style.width === '100%');

const succeeded = updater();
succeeded.updateJob({ id: 'j1', name: 'meow', version: '1.0.0', phase: 'done', done: true, ok: true });
check('a successful job closes the dialog', succeeded.nodes.jobModal.classList.hidden);

const failed = updater();
failed.updateJob({ id: 'j1', name: 'meow', version: '1.0.0', phase: 'error', done: true, ok: false, message: '验签失败' });
check('a failed job stays visible', !failed.nodes.jobModal.classList.hidden);
check('a failed job marks the card', failed.nodes.jobPanel.className === 'job failed');
check('a failed job keeps its message', failed.nodes.jobMessage.textContent === '验签失败');

const closed = updater('j1');
closed.updateJob({ id: 'j1', name: 'meow', version: '1.0.0', phase: 'downloading', total: 1000, downloaded: 100 });
check('收起 keeps the current job hidden', closed.nodes.jobModal.classList.hidden);
check('收起 leaves the reopen button visible', !closed.nodes.jobReopen.classList.hidden);
check('the reopen button names the job and percentage', closed.nodes.jobReopenLabel.textContent === '下载中 · meow 10%');
check('the reopen button carries the full title', closed.nodes.jobReopen.title === '打开安装进度：meow 1.0.0');

closed.updateJob({ id: 'j1', name: 'meow', version: '1.0.0', phase: 'downloading', total: 1000, downloaded: 850 });
check('the hidden job keeps updating the reopen percentage', closed.nodes.jobReopenLabel.textContent === '下载中 · meow 85%');

const hiddenFailure = updater('j1');
hiddenFailure.updateJob({ id: 'j1', name: 'meow', version: '1.0.0', phase: 'error', done: true, ok: false, message: '验签失败' });
check('a failure ends the reopen button', hiddenFailure.nodes.jobReopen.classList.hidden);
check('a hidden failure does not pop the dialog', hiddenFailure.nodes.jobModal.classList.hidden);

const hiddenSuccess = updater('j1');
hiddenSuccess.updateJob({ id: 'j1', name: 'meow', version: '1.0.0', phase: 'done', done: true, ok: true });
check('a hidden success ends the reopen button', hiddenSuccess.nodes.jobReopen.classList.hidden);

const next = updater('j1');
next.updateJob({ id: 'j2', name: 'meow', version: '1.0.1', phase: 'downloading', total: 1000, downloaded: 100 });
check('a new job reopens the dialog', !next.nodes.jobModal.classList.hidden);
check('a new job hides the reopen button', next.nodes.jobReopen.classList.hidden);

// -- removed publisher text -------------------------------------------------

check('the publisher key id is not rendered', !/publisher\.keyId/.test(body) && !body.includes("' · key '"));
check('the signing-key note is gone', !body.includes('发布者由包的签名 key 决定'));

// -- the space refusal dialog ----------------------------------------------

const spaceStart = body.indexOf('function spaceRecovery(');
const spaceEnd = body.indexOf('async function hostSpaceRefusal(');
if (spaceStart < 0 || spaceEnd < 0) throw new Error('page markers moved: space dialog');
const spaceRecovery = new Function(body.slice(spaceStart, spaceEnd) + '\nreturn spaceRecovery;')();

const roomy = spaceRecovery({
  id: 'demo', need: 10, installed: 4, root: '/data/plugins',
  roots: [{ root: '/data/plugins', free: 6 }, { root: '/mnt/sd', free: 999 }],
});
check('only the root the host checked supplies free bytes', roomy.free === 6);
check('an uninstall is offered when it covers the shortfall', roomy.canUninstall);

const tight = spaceRecovery({
  id: 'demo', need: 10, installed: 4, root: '/data/plugins',
  roots: [{ root: '/data/plugins', free: 5 }],
});
check('a shortfall bigger than the old copy does not offer an uninstall', !tight.canUninstall);

const fresh = spaceRecovery({ id: 'demo', need: 10, installed: 0, root: null, roots: [] });
check('a refusal with no root and no old copy cannot uninstall', fresh.free === null && !fresh.canUninstall);

const unmeasured = spaceRecovery({
  id: 'demo', need: 10, installed: 4, root: '/mnt/sd',
  roots: [{ root: '/mnt/sd', free: null }],
});
check('an unmeasured root is not treated as zero bytes', unmeasured.free === null && !unmeasured.canUninstall);

const spaceSource = body.slice(spaceStart, body.indexOf('// The progress dialog can be collapsed'));
check('the space dialog reuses the modal card', spaceSource.includes("card.className = 'modal-card space-card'"));
check('the space dialog uses the shared action row', spaceSource.includes("actions.className = 'modal-actions'"));
check('the space dialog has a warning badge', spaceSource.includes("icon.className = 'space-icon'"));
check(
  'the space dialog shows the numbers as stat tiles',
  spaceSource.includes("stats.className = 'space-stats'") &&
    spaceSource.includes("stat('需要'") &&
    spaceSource.includes("stat('当前可用'"),
);
check(
  'the space dialog no longer builds a table panel',
  !spaceSource.includes("className = 'panel'") && !spaceSource.includes("className = 'row'"),
);
check(
  'Escape closes the space dialog before the detail',
  spaceSource.includes("event.key === 'Escape'") && spaceSource.includes('stopPropagation()'),
);
check('the space dialog returns focus to the install action', spaceSource.includes('previous.focus()'));

const spaceCardRule = css.match(/\.space-card\s*\{([^}]*)\}/);
check('the space card is a narrow modal', /width:\s*min\(480px,\s*100%\)/.test(spaceCardRule ? spaceCardRule[1] : ''));
const spaceStatRule = css.match(/\.space-stat\s*\{([^}]*)\}/);
check('the stat tiles use the page background', /background:\s*var\(--bg\)/.test(spaceStatRule ? spaceStatRule[1] : ''));

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('all checks passed');
