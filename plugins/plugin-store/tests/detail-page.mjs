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
    body.includes('if (!DEEP_LINK) return;') &&
    body.includes("window.parent.postMessage({ type: 'svcd:close-plugin-window' }, location.origin)") &&
    body.includes('finishInstall();'),
);
check(
  'the close only fires for a deep link inside a window',
  body.includes('if (!window.parent || window.parent === window) return;'),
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
