// The detail URL is a page, not a modal: `?plugin=<id>` hides the store shell,
// the list navigates to that URL, and the close controls go back to the list.
// These checks read the page source (same style as detail-links.mjs).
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
  'the plugin query parameter switches the page',
  body.includes("const PAGE_PLUGIN = new URLSearchParams(location.search).get('plugin');") &&
    body.includes("if (PAGE_PLUGIN) document.body.classList.add('detail-page');"),
);
check(
  'closing the detail page closes the console window instead of going back',
  body.includes("window.parent.postMessage({ type: 'svcd:close-plugin-window' }, location.origin)") &&
    body.includes('window.close();') &&
    !body.includes("location.href = 'index.html'"),
);
check(
  'rows navigate to the detail URL instead of opening a modal',
  body.includes('function detailHref(name)') &&
    body.includes('location.href = detailHref(row.name);') &&
    !body.includes('openDetail(row, entry);\n    actionCell.appendChild(detailButton)'),
);
check(
  'a missing plugin falls back to the list',
  body.includes("document.body.classList.remove('detail-page');") &&
    body.includes("showNotice('商店目录里没有 ' + wanted, 'warn');"),
);
check(
  'a finished install in the console view closes the window back to the console',
  body.includes('function finishInstall()') &&
    body.includes('if (!PAGE_PLUGIN || !EMBEDDED) return;') &&
    body.includes("window.parent.postMessage({ type: 'svcd:close-plugin-window' }, location.origin)") &&
    body.includes('finishInstall();'),
);
check(
  'the page hides the store shell',
  page.includes('body.detail-page header,') &&
    page.includes('body.detail-page section.panel,') &&
    page.includes('body.detail-page #detailmodal { position: static'),
);
check(
  'the install bar is pinned to the bottom',
  page.includes('body.detail-page .detail-card .modal-actions { position: fixed;'),
);
check(
  'Markdown tables get a scroll wrapper and a table style',
  page.includes('.markdown-table-wrap {') &&
    page.includes('.markdown-table th, .markdown-table td {'),
);

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('detail page: ok');
