// A plugin without its own icon still has to look like something. The page
// picks a default from the catalog's `has_ui`: window illustration for a UI
// plugin, terminal for headless. An old row without the flag gets the headless
// default. These checks read the real page and the real assets.
//
//   node plugins/plugin-store/tests/default-icon.mjs
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const web = join(here, '..', 'package', 'payload', 'web');
const page = readFileSync(join(web, 'index.html'), 'utf8');
const body = page.split('<script type="module">')[1].split('</script>')[0];

const start = body.indexOf('  const DEFAULT_UI_ICON');
const end = body.indexOf('  function iconNode', start);
if (start < 0 || end < 0) throw new Error('page markers moved: default icon block');
const source = body.slice(start, end);
const { defaultIconFor } = new Function(source + '\nreturn { defaultIconFor };')();

let failures = 0;
function check(name, condition, detail) {
  if (condition) {
    console.log('ok   ' + name);
  } else {
    failures += 1;
    console.log('FAIL ' + name + (detail === undefined ? '' : ': ' + JSON.stringify(detail)));
  }
}

check('a UI plugin gets the window icon', defaultIconFor({ has_ui: true }) === 'default-ui.svg');
check(
  'a headless plugin gets the terminal icon',
  defaultIconFor({ has_ui: false }) === 'default-headless.svg',
);
check('an old row without the flag defaults to headless', defaultIconFor({}) === 'default-headless.svg');
check('a missing entry cannot break the fallback', defaultIconFor(null) === 'default-headless.svg');
check(
  'an unreachable raw icon retries the githack mirror',
  /image\.onerror = \(\) => \{[\s\S]*raw\.githack\.com[\s\S]*letterIcon/.test(page),
);
check(
  'only a real boolean counts as UI',
  defaultIconFor({ has_ui: 'true' }) === 'default-headless.svg',
);

for (const name of ['default-ui.svg', 'default-headless.svg']) {
  const svg = readFileSync(join(web, name), 'utf8');
  check(name + ' is an SVG', svg.trimStart().startsWith('<svg'));
  check(name + ' has no script', !/<script/i.test(svg));
}

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('all checks passed');
