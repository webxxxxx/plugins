// Category bar: the catalog tool filters server-side, so the page only has to
// (a) pass the selected category with every search and (b) lay the fixed
// vocabulary out as flat icon+label tabs. These checks run those helpers plus
// the control wiring.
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
if (start < 0 || end < 0) throw new Error('page markers moved: category bar');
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
  const tabs = [];
  const categoryBar = {
    hidden: true,
    replaceChildren: (...buttons) => tabs.splice(0, tabs.length, ...buttons),
  };
  const document = {
    createElement: () => ({
      type: '',
      className: '',
      dataset: {},
      attrs: {},
      children: [],
      setAttribute(name, value) {
        this.attrs[name] = value;
      },
      append(...children) {
        this.children.push(...children);
      },
    }),
  };
  const module = new Function(
    'state',
    'HOST',
    'categoryBar',
    'document',
    source + '\nreturn { listArgs, CATEGORY_TABS, categoryLabel, renderCategoryBar };',
  )(state, HOST, categoryBar, document);
  return { state, categoryBar, tabs, ...module };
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
  const { listArgs } = harness('tools');
  check('the selected category travels with the search', listArgs(2).category === 'tools', listArgs(2));
}

{
  const { CATEGORY_TABS } = harness('');
  const labels = CATEGORY_TABS.filter((tab) => tab.slug).map((tab) => tab.label);
  check('the vocabulary is six two-character buckets', labels.join(',') === '工具,游戏,影音,社交,生活,理财', labels);
  check(
    'the vocabulary slugs match the manifest contract',
    CATEGORY_TABS.map((tab) => tab.slug).join(',') === ',tools,game,media,social,life,finance',
    CATEGORY_TABS.map((tab) => tab.slug),
  );
}

{
  const { state, renderCategoryBar, categoryBar, tabs } = harness('');
  renderCategoryBar({ categories: [{ name: 'tools', count: 8 }] });
  check('the bar appears when the store reports categories', categoryBar.hidden === false);
  check('every vocabulary tab is laid out flat', tabs.length === 7, tabs.length);
  check(
    'each tab carries an icon and a label',
    tabs.every((tab) => tab.children.length === 2),
    tabs.map((tab) => tab.children.length),
  );
  check(
    'the first tab is 全部 and is selected by default',
    tabs[0].dataset.category === '' && tabs[0].className.includes('active'),
    tabs[0].className,
  );

  state.category = 'game';
  renderCategoryBar({ categories: [] });
  const game = tabs.find((tab) => tab.dataset.category === 'game');
  check('the selected category is highlighted', game && game.className.includes('active'), game && game.className);

  state.category = 'network';
  renderCategoryBar({ categories: [{ name: 'network', count: 1 }] });
  check(
    'a category the store reports but the vocabulary lacks is appended',
    tabs.some((tab) => tab.dataset.category === 'network'),
    tabs.map((tab) => tab.dataset.category),
  );
  check('and it keeps the selection', tabs.find((tab) => tab.dataset.category === 'network').className.includes('active'));

  state.category = 'gone';
  renderCategoryBar({ categories: [{ name: 'tools', count: 8 }] });
  check('an unknown selection falls back to 全部', state.category === '');
}

{
  const { renderCategoryBar, categoryBar, tabs } = harness('');
  renderCategoryBar({});
  check('an old store without `categories` hides the whole bar', categoryBar.hidden === true);
  check('and lays out nothing', tabs.length === 0);
}

check('the page has the flat category bar', /id="category-bar"/.test(page) && !/id="category"/.test(page));
check(
  'clicking a tab resets to page 1 and reloads',
  body.includes('button.dataset.category = tab.slug;') &&
    body.includes('state.category = button.dataset.category;') &&
    body.includes('load({ quiet: true });'),
);
check(
  'an empty category gets its own empty state',
  body.includes("categoryLabel(state.category) + '分类还没有插件'"),
);
check(
  'hovering an active category tab keeps its white label',
  /\.category-tab:hover:not\(:disabled\):not\(\.active\)/.test(page) &&
    /\.category-tab\.active\s*\{[^}]*color:\s*#fff/.test(page),
);
check(
  'the old hover rule that repaints the active label is gone',
  !/\.category-tab:hover:not\(:disabled\)\s*\{[^}]*color:\s*var\(--accent\)/.test(page),
);

if (failures > 0) {
  console.log(failures + ' failure(s)');
  process.exit(1);
}
