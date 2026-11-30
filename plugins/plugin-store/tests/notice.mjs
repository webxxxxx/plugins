// Notices at the top of the store are floating status lines, not a permanent
// transcript: they do not push the header/toolbar around, and each one can be
// closed with its own ×.
//
//   node plugins/plugin-store/tests/notice.mjs
//
// "插件列表已更新" and "空间不够" used to stay forever, so an old message hid
// the next event. They now clear themselves after at most ten seconds, a newer
// notice replaces the timer instead of stacking, and the × clears immediately.
// These checks run the real `showNotice` / `clearNotice` with a fake clock.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const page = readFileSync(join(here, '..', 'package', 'payload', 'web', 'index.html'), 'utf8');
const css = page.split('<style>')[1].split('</style>')[0];
const body = page.split('<script type="module">')[1].split('</script>')[0];

const start = body.indexOf('  const NOTICE_TTL_MS = 10000;');
const end = body.indexOf('  // Compare catalog versions', start);
if (start < 0 || end < 0) throw new Error('page markers moved: notice block');
const source = body.slice(start, end);

let failures = 0;
function check(name, condition, detail) {
  if (condition) {
    console.log('ok   ' + name);
  } else {
    failures += 1;
    console.log('FAIL ' + name + (detail === undefined ? '' : ': ' + JSON.stringify(detail)));
  }
}

function fakeClock() {
  let next = 1;
  const timers = new Map();
  return {
    timers,
    setTimeout(fn, ms) {
      const id = next;
      next += 1;
      timers.set(id, { fn, ms });
      return id;
    },
    clearTimeout(id) {
      timers.delete(id);
    },
    runAll() {
      const pending = [...timers.values()];
      timers.clear();
      for (const timer of pending) timer.fn();
    },
  };
}

const clock = fakeClock();
const notice = { textContent: '', className: 'notice hidden' };
const noticeText = { textContent: '' };
const noticeClose = {};
const { showNotice, clearNotice, NOTICE_TTL_MS } = new Function(
  'notice',
  'noticeText',
  'noticeClose',
  'setTimeout',
  'clearTimeout',
  source + '\nreturn { showNotice, clearNotice, NOTICE_TTL_MS };',
)(notice, noticeText, noticeClose, clock.setTimeout, clock.clearTimeout);

check('the limit is at most ten seconds', NOTICE_TTL_MS <= 10000, NOTICE_TTL_MS);
check('the notice has a close button wired to it', typeof noticeClose.onclick === 'function');

const noticeRule = css.match(/#notice\s*\{([^}]*)\}/);
check(
  'the page notice floats over the content',
  /position:\s*fixed/.test(noticeRule ? noticeRule[1] : '') &&
    /max-width:\s*min\(560px, calc\(100vw - 24px\)\)/.test(noticeRule ? noticeRule[1] : ''),
);
check('the notice sits above every dialog', /z-index:\s*80/.test(noticeRule ? noticeRule[1] : ''));
check(
  'the notice markup carries the close button',
  page.includes('id="noticeclose"') && page.includes('aria-label="关闭通知"'),
);
check(
  'inline detail warnings keep the in-flow style',
  /\.notice \{ border-radius: 8px; padding: 9px 12px; margin: 10px 0;/.test(css),
);

showNotice('插件列表已更新', 'ok');
check('a notice is visible', noticeText.textContent === '插件列表已更新' && notice.className === 'notice ok');
check('a notice arms one timer', clock.timers.size === 1);
check(
  'the timer is within the limit',
  [...clock.timers.values()].every((timer) => timer.ms <= 10000),
  [...clock.timers.values()].map((timer) => timer.ms),
);

clock.runAll();
check('the notice clears itself', notice.className === 'notice hidden' && noticeText.textContent === '');
check('the fired timer is gone', clock.timers.size === 0);

showNotice('空间不够，更新失败', 'bad');
check('a failure notice is visible', notice.className === 'notice bad');
clock.runAll();
check('a failure notice also clears itself', notice.className === 'notice hidden');

showNotice('第一条', 'warn');
showNotice('第二条', 'ok');
check('a newer notice replaces the text', noticeText.textContent === '第二条');
check('a newer notice replaces the timer instead of stacking', clock.timers.size === 1);
clock.runAll();
check('only the newest notice is live', notice.className === 'notice hidden' && clock.timers.size === 0);

showNotice('马上清掉', 'ok');
noticeClose.onclick();
check('the close button hides the notice', notice.className === 'notice hidden' && noticeText.textContent === '');
check('the close button cancels the timer', clock.timers.size === 0);

showNotice('手动清掉', 'warn');
clearNotice();
check('an explicit clear hides the notice', notice.className === 'notice hidden' && noticeText.textContent === '');
check('an explicit clear cancels the timer', clock.timers.size === 0);

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('all checks passed');
