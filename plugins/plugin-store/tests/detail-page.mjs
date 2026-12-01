// The detail is the store's modal. `?plugin=<id>` opens that modal after the
// catalog load (the console's version link), and an install started from such a
// deep link closes the console window once it lands. Both entries reuse the
// list's install/upgrade flow; there is no separate detail page.
//
//   node plugins/plugin-store/tests/detail-page.mjs
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const page = readFileSync(join(here, '..', 'package', 'payload', 'web', 'index.html'), 'utf8');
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

check(
  'the deep link opens the detail modal after the catalog load',
  body.includes("const wanted = new URLSearchParams(location.search).get('plugin');") &&
    body.includes('openDetail(row, pickVariant(row, [installedDevice, HOST.device, \'\']));') &&
    body.includes("showNotice('商店目录里没有 ' + wanted, 'warn');"),
);
check(
  'the list still opens the modal in place',
  body.includes('nameCell.onclick = () => openDetail(row, entry);') &&
    body.includes('detailButton.onclick = () => openDetail(row, entry);'),
);
check(
  'there is no separate page form left',
  !body.includes('document.body.classList.add(\'detail-page\')') &&
    !page.includes('body.detail-page header') &&
    !body.includes('closeDetailPage'),
);
check(
  'a finished install from the console closes that window',
  body.includes('function finishInstall()') &&
    body.includes('if (!DEEP_LINK) return false;') &&
    body.includes("window.parent.postMessage({ type: 'svcd:close-plugin-window' }, location.origin)") &&
    body.includes('if (!finishInstall()) load({ refreshInstalled: true });'),
);
check(
  'a finished host job closes an embedded window instead of reloading a dead frame',
  body.includes('startHostPoll(result.job.job)') && !body.includes('function restartSelf('),
);
check(
  'the close only fires for a deep link inside a window',
  body.includes('if (!EMBEDDED) return false;') &&
    body.includes('if (!window.parent || window.parent === window) return false;'),
);
check(
  'the install action sits in the footer, below the scrolling body',
  page.indexOf('id="detailinstall"') > page.indexOf('<div class="detail-scroll"') &&
    page.indexOf('id="detailinstall"') > page.indexOf('<div class="detail-foot">') &&
    page.indexOf('id="detailfootclose"') > page.indexOf('<div class="detail-foot">') &&
    page.indexOf('id="detailfootclose"') < page.indexOf('id="detailinstall"'),
);
const detailMarkup = page.slice(page.indexOf('<div id="detailmodal"'), page.indexOf('</main>'));
check(
  'the footer is the only action row, and the head only closes',
  detailMarkup.includes('<div class="detail-foot">') &&
    detailMarkup.includes('id="detailfootclose"') &&
    !detailMarkup.includes('id="detailclose2"') &&
    !detailMarkup.includes('modal-actions') &&
    !detailMarkup.includes('id="detailinstall" class="primary small">安装</button>\n          <button id="detailclose"'),
);
check(
  'an embedded detail is the page, not a card over the list',
  body.includes("const EMBEDDED = DEEP_LINK && window.parent !== window;") &&
    body.includes("if (EMBEDDED) document.body.classList.add('embedded');") &&
    page.includes('body.embedded #detailmodal {') &&
    page.includes('body.embedded .detail-card {') &&
    !page.includes('body.embedded .detail-close { display: none; }') &&
    page.includes('id="detailclose"'),
);
check(
  'the detail close X matches the console size and hover',
  /\.detail-close \{[^}]*display: inline-flex;[^}]*width: 36px;[^}]*height: 36px;[^}]*padding: 0;[^}]*border-radius: 8px;/.test(page) &&
    /\.detail-close svg \{[^}]*width: 16px;[^}]*height: 16px;/.test(page) &&
    /\.detail-close:hover:not\(:disabled\) \{[^}]*background: var\(--bg\);[^}]*color: var\(--ink\);/.test(page) &&
    page.includes('id="detailclose"') &&
    page.includes('<svg viewBox="0 0 24 24"') &&
    page.includes('.detail-foot button { padding: 8px 14px; }'),
);
check(
  'an unavailable detail leaves a quiet note, with the summary kept above it',
  page.indexOf('id="detailsummary"') < page.indexOf('id="detailbody"') &&
    body.includes('if (!result || result.warning || !result.markdown)') &&
    body.includes("console.warn('详细说明不可用：'") &&
    !body.includes('详细说明来自最后一次成功的抓取'),
);
check(
  'a failed detail stays inline with a retry',
  body.includes("row.className = 'detail-more-error'") &&
    body.includes("retry.textContent = '重试'") &&
    body.includes('retry.onclick = () => {'),
);
check(
  'a running job keeps the detail action disabled and names the phase',
  body.includes('function syncDetailAction()') &&
    body.includes('detailInstall.disabled = Boolean(job);') &&
    body.includes("(PHASE[job.phase] || '安装') + '…'"),
);
check(
  'the store upgrade confirmation also shows in the detail header',
  body.includes("detailInstall.classList.toggle('confirm', confirming && !job);") &&
    body.includes("confirming ? '确认升级'"),
);
check(
  'Markdown tables get a scroll wrapper and a table style',
  page.includes('.markdown-table-wrap {') &&
    page.includes('.markdown-table th, .markdown-table td {'),
);
check(
  'Markdown tables stay tables under the phone card layout',
  /\.markdown-table \{ display: table; min-width: 480px; \}/.test(page) &&
    page.includes('.markdown-table thead { display: table-header-group; }'),
);

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('detail page: ok');
