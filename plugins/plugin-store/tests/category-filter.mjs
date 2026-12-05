// Category filter: the catalog tool filters server-side, so the page only has
// to (a) pass the selected category with every search and (b) build its options
// from the vocabulary the catalog reports. These checks run those two helpers
// plus the control wiring.
//
//   node plugins/plugin-store/tests/category-filter.mjs
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const page = readFileSync(join(here, '..', 'package', 'payload', 'web', 'index.html'), 'utf8');
const body = page.split('<script type="module">')[1].split('</script>')[0];

const start = body.indexOf('  function listArgs');
const end = body.indexOf('  /**\n   * The installed/not filter', start);
if (start < 0 || end < 0) throw new Error('page markers moved: category filter');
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

function harness(category) {
  const state = { category };
  const HOST = { platform: 'x86_64-unknown-linux-gnu', device: 'sr6110' };
  const selected = [];
  const categorySelect = {
    hidden: true,
    replaceChildren: (...options) => selected.splice(0, selected.length, ...options),
  };
  const document = {
    createElement: () => ({ value: '', textContent: '', selected: false }),
  };
  const { listArgs, syncCategories } = new Function(
    'state',
    'HOST',
    'categorySelect',
    'document',
    source + '\nreturn { listArgs, syncCategories };',
  )(state, HOST, categorySelect, document);
  return { state, listArgs, syncCategories, categorySelect, selected };
}

{
  const { listArgs } = harness('');
  check('an empty selection sends no category', listArgs(1).category === undefined, listArgs(1));
  check(
    'the request keeps the device scope and platform',
    listArgs(1).scope === 'device' && listArgs(1).platform === 'x86_64-unknown-linux-gnu',
    listArgs(1),
  );
}

{
  const { listArgs } = harness('network');
  check('the selected category travels with the search', listArgs(2).category === 'network', listArgs(2));
}

{
  const { state, syncCategories, categorySelect, selected } = harness('');
  syncCategories({ categories: [{ name: 'network', count: 2 }, { name: 'remote', count: 1 }] });
  check('the control appears once the catalog reports categories', categorySelect.hidden === false);
  check(
    'options are 全部分类 plus every reported category',
    selected.map((option) => option.value).join(',') === ',network,remote',
    selected.map((option) => option.value),
  );
  check('an unselected state highlights 全部分类', selected[0].selected && !selected[1].selected);

  state.category = 'remote';
  syncCategories({ categories: [{ name: 'network', count: 2 }, { name: 'remote', count: 1 }] });
  check(
    'the current category stays selected across reloads',
    selected[2].selected && !selected[1].selected,
  );

  state.category = 'gone';
  syncCategories({ categories: [{ name: 'network', count: 2 }] });
  check('a category the catalog no longer reports falls back to 全部', state.category === '');
}

{
  const { syncCategories, categorySelect, selected } = harness('');
  syncCategories({});
  check('an old catalog without categories hides the control', categorySelect.hidden === true);
  check('and leaves no stale options', selected.length === 0);
}

check('the page has the category control', /id="category"/.test(page));
check(
  'switching the category resets to page 1 and reloads',
  body.includes('state.category = categorySelect.value;') && body.includes('load({ quiet: true });'),
);

if (failures > 0) {
  console.log(failures + ' failure(s)');
  process.exit(1);
}
