// Installed / not-installed filter: the rows are filtered in the page because
// the catalog tool only paginates. Filtering just the current page would make
// the pager and "共 N 个" lie, so the page reads every page once and paginates
// the filtered rows itself. These checks run those two pure helpers.
//
//   node plugins/plugin-store/tests/installed-filter.mjs
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const page = readFileSync(join(here, '..', 'package', 'payload', 'web', 'index.html'), 'utf8');
const body = page.split('<script type="module">')[1].split('</script>')[0];

const start = body.indexOf('  function filterRows');
const end = body.indexOf('  async function load(', start);
if (start < 0 || end < 0) throw new Error('page markers moved: installed filter');
const source = body.slice(start, end);

const { filterRows, pageSlice } = new Function(source + '\nreturn { filterRows, pageSlice };')();

let failures = 0;
function check(name, condition, detail) {
  if (condition) {
    console.log('ok   ' + name);
  } else {
    failures += 1;
    console.log('FAIL ' + name + (detail === undefined ? '' : ': ' + JSON.stringify(detail)));
  }
}

const items = ['a', 'b', 'c', 'd'].map((name) => ({ name }));
const installed = new Map([['a', '1.0.0'], ['c', '2.0.0']]);

check(
  '全部 returns every row',
  filterRows(items, installed, 'all').map((row) => row.name).join(',') === 'a,b,c,d',
);
check(
  '已安装 keeps only installed rows',
  filterRows(items, installed, 'installed').map((row) => row.name).join(',') === 'a,c',
);
check(
  '未安装 keeps only missing rows',
  filterRows(items, installed, 'missing').map((row) => row.name).join(',') === 'b,d',
);

const many = Array.from({ length: 25 }, (_, index) => ({ name: 'p' + index }));
const second = pageSlice(many, 2, 10);
check('page 2 starts at row 11', second.items[0].name === 'p10', second.items[0]);
check('page 2 has ten rows', second.items.length === 10, second.items.length);
check('pages round up', second.pages === 3, second.pages);
check('total is the filtered total', second.total === 25, second.total);

const clamped = pageSlice(many, 99, 10);
check('a page past the end clamps to the last page', clamped.page === 3, clamped.page);
check('a clamped page still has rows', clamped.items.length === 5, clamped.items.length);

const empty = pageSlice([], 1, 20);
check('an empty filter shows one empty page', empty.pages === 1 && empty.items.length === 0, empty);
check('an empty filter keeps its page size', empty.page_size === 20, empty.page_size);

// The control must exist and drive the state; helpers alone do not ship a UI.
check(
  'the page has the three-way filter control',
  /data-filter="all"/.test(page) && /data-filter="installed"/.test(page) && /data-filter="missing"/.test(page),
);
check(
  'switching the filter resets to page 1 and reloads',
  body.includes("state.page = 1;") && body.includes("load({ refreshInstalled: true });"),
);
check(
  'a filtered load reads every catalog page before paginating',
  body.includes('await fullCatalog()') && body.includes('pageSlice(filterRows('),
);
check(
  'the unfiltered view still asks for the current page',
  body.includes("call('search', listArgs(state.page))"),
);

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('all checks passed');
