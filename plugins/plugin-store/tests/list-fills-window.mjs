// The store is a window, not a document: the page column fills the viewport and
// the list panel takes the room the header and toolbar leave, so a four-row
// catalog is a four-row list stretched to the bottom instead of a card floating
// over a large empty background. The pager stays on the panel's bottom edge.
//
//   node plugins/plugin-store/tests/list-fills-window.mjs
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const page = readFileSync(join(here, '..', 'package', 'payload', 'web', 'index.html'), 'utf8');

let failures = 0;
function check(name, condition, detail) {
  if (condition) {
    console.log('ok   ' + name);
  } else {
    failures += 1;
    console.log('FAIL ' + name + (detail === undefined ? '' : ': ' + JSON.stringify(detail)));
  }
}

/** The one `selector { … }` rule, or "" — the file has one rule per selector. */
function rule(selector) {
  const start = page.indexOf('  ' + selector + ' {');
  if (start < 0) return '';
  return page.slice(start, page.indexOf('}', start));
}

const main = rule('main');
check('the page column fills the viewport', /min-height:\s*100dvh/.test(main), main.trim());
check('main lays its children out in a column', /display:\s*flex/.test(main) && /flex-direction:\s*column/.test(main), main.trim());
check(
  'the header and toolbar keep their height',
  /main > header, main > \.toolbar \{ flex: 0 0 auto; \}/.test(page),
);
check('the column has the same margin at the top and the bottom', /padding:\s*32px 20px;/.test(main), main.trim());
check('the note under the list is gone', !page.includes('store-foot') && !page.includes('只显示当前设备可用的包'));
check('one vertical rhythm above the list', /\.toolbar \{[^}]*margin:\s*14px 0;/.test(page), rule('.toolbar').trim());

const panel = rule('main > .panel');
check('the list panel takes the leftover height', /flex:\s*1 1 auto/.test(panel), panel.trim());
check('the panel stacks the table and the pager', /display:\s*flex/.test(panel) && /flex-direction:\s*column/.test(panel), panel.trim());
check('the panel may shrink below its content', /min-height:\s*0/.test(panel), panel.trim());

check('the table area grows inside the panel', /flex:\s*1 1 auto/.test(rule('.table-wrap')), rule('.table-wrap').trim());
check('the pager stays fixed on the panel bottom', /flex:\s*0 0 auto/.test(rule('.pager')), rule('.pager').trim());
check('the table still scrolls sideways when it has to', /overflow-x:\s*auto/.test(rule('.table-wrap')), rule('.table-wrap').trim());
check('a phone keeps the card list', /\.panel, \.table-wrap \{ background: transparent/.test(page));

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('list-fills-window: ok');
