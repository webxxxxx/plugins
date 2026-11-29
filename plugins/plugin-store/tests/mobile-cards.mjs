// On a phone one plugin is one card. The list used to be a single sheet with
// separator lines, which read as a table whose columns had fallen apart; the
// shell now drops its own frame and every row carries the surface, border and
// shadow. The desktop table keeps its five columns and its own panel.
//
//   node plugins/plugin-store/tests/mobile-cards.mjs
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const page = readFileSync(join(here, '..', 'package', 'payload', 'web', 'index.html'), 'utf8');
const css = page.split('<style>')[1].split('</style>')[0];

let failures = 0;
function check(name, condition, detail) {
  if (condition) {
    console.log('ok   ' + name);
  } else {
    failures += 1;
    console.log('FAIL ' + name + (detail === undefined ? '' : ': ' + JSON.stringify(detail)));
  }
}

function mediaBlock(source, query) {
  const start = source.indexOf('@media (' + query + ') {');
  if (start < 0) return '';
  const open = source.indexOf('{', start);
  let depth = 0;
  for (let index = open; index < source.length; index += 1) {
    if (source[index] === '{') depth += 1;
    else if (source[index] === '}') {
      depth -= 1;
      if (depth === 0) return source.slice(open + 1, index);
    }
  }
  return '';
}

function rule(source, selector) {
  const start = source.indexOf(selector + ' {');
  if (start < 0) return '';
  const end = source.indexOf('}', start);
  return source.slice(start, end);
}

const phone = mediaBlock(css, 'max-width: 720px');
check('the phone breakpoint exists', phone.length > 0);

const shell = rule(phone, '.panel, .table-wrap');
check('the list shell drops its own frame on a phone',
  /background:\s*transparent/.test(shell) && /border:\s*0/.test(shell) && /box-shadow:\s*none/.test(shell));

const rows = rule(phone, 'tbody');
check('phone rows are a column with a real gap',
  /display:\s*flex/.test(rows) && /flex-direction:\s*column/.test(rows) && /gap:\s*10px/.test(rows));

const row = rule(phone, 'tbody tr');
check('a phone row is its own card', /display:\s*grid/.test(row)
  && /background:\s*var\(--panel\)/.test(row)
  && /border:\s*1px solid var\(--line\)/.test(row)
  && /border-radius:\s*12px/.test(row)
  && /box-shadow:\s*var\(--shadow\)/.test(row));
check('a card keeps the theme colours', !/#fff\b|#ffffff/i.test(row));

const pager = rule(phone, '.pager');
check('the pager is a card too', /background:\s*var\(--panel\)/.test(pager) && /border:\s*1px solid var\(--line\)/.test(pager));

// The desktop side must stay the five-column table inside the panel.
const table = rule(css, 'table');
check('the desktop table keeps its five columns', /min-width:\s*720px/.test(table));
const desktopPanel = rule(css, '.panel');
check('the desktop list keeps its panel', /background:\s*var\(--panel\)/.test(desktopPanel) && /border:\s*1px solid var\(--line\)/.test(desktopPanel));

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('all checks passed');
