// The console links a row's version into the store with `?plugin=<id>`; the
// page has to open that plugin's detail once, after the first catalog load.
// These checks read the page source so the link cannot silently disappear.
//
//   node plugins/plugin-store/tests/deep-link.mjs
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

const openCall = "openDetail(row, pickVariant(row, [installedDevice, HOST.device, '']))";

check(
  'the plugin query parameter is read',
  body.includes("new URLSearchParams(location.search).get('plugin')"),
);
check(
  'the link is opened exactly once',
  body.includes('let linkedOpened = false;') &&
    body.includes('if (linkedOpened) return;') &&
    body.includes('linkedOpened = true;'),
);
check(
  'the row is looked up in the full catalog',
  body.includes('const catalog = await fullCatalog();') &&
    body.includes('candidate.name === wanted'),
);
check(
  'it opens the same detail as the row button',
  body.includes(openCall) &&
    body.includes('const installedVersion = state.installed.get(row.name);'),
);
check(
  'a missing plugin warns and keeps the list',
  body.includes("showNotice('商店目录里没有 ' + wanted, 'warn')"),
);
check(
  'it runs after the first load',
  body.includes('loadCompat().then(() => load()).then(() => {\n    resumeHostJob();\n    openLinkedDetail();\n  });'),
);

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('deep link: ok');
