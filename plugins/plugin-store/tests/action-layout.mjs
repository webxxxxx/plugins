// The list action column has two buttons per row. Their labels differ in width
// ("已安装" vs "下载安装"), so the column uses fixed widths; otherwise the
// detail and action buttons start at a different x on every row. The store's
// own upgrade asks for a second click, and that confirmation is yellow.
//
//   node plugins/plugin-store/tests/action-layout.mjs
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

const detailRule = css.match(/\.cell-action \.detail-action\s*\{([^}]*)\}/);
const actionRule = css.match(/\.cell-action \.action-button\s*\{([^}]*)\}/);
check('the detail button has a fixed column width', /width:\s*52px/.test(detailRule ? detailRule[1] : ''));
check('the action button has a fixed column width', /width:\s*76px/.test(actionRule ? actionRule[1] : ''));

check('the detail button carries its column class', body.includes("detailButton.className = 'small detail-action'"));
check('the action button carries its column class', body.includes("button.className = 'action-button '"));

// A yellow fill needs its own variables: `primary` is the ordinary blue action.
check('the confirm colour is defined', /--confirm:\s*#[0-9a-f]{6}/i.test(css));
check('the confirm rule uses that colour', /\.cell-action button\.confirm[^{]*\{[^}]*background:\s*var\(--confirm\)/.test(css));
check('the confirming state selects the confirm style', body.includes("confirming ? 'confirm small'"));

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('all checks passed');
