// The detail page's outbound links live in the header, not at the end of a
// long README, and the issue tracker is derived instead of being a catalog
// field. These checks read the page source: the modal markup, the link row and
// the render call that fills it.
//
//   node plugins/plugin-store/tests/detail-links.mjs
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
  'the header owns the outbound links',
  page.includes('id="detailheadlinks"') && page.includes('.detail-head-links {'),
);
check(
  'the old footer link row is gone',
  !page.includes('detaillinks') && !page.includes('class="detail-links"'),
);
check('the raw-document link is gone', !page.includes('查看原文'));
check(
  'the homepage link goes into the header row',
  body.includes('detailHeadLinks.appendChild(homepage)'),
);
check(
  'the catalog tool supplies the tracker, with the old derivation as fallback',
  body.includes('entry.issues_url || issuesUrl(entry.homepage, entry.url)'),
);
check(
  'a truncated document points at the homepage instead of the raw link',
  body.includes('完整内容见上方「项目主页」'),
);
check(
  'the header row hides itself when a plugin has no links',
  page.includes('.detail-head-links:empty { display: none; }'),
);
check(
  'every detail link shares one colour and one hover state',
  page.includes(
    '.detail-card a, .detail-card a:visited { color: var(--accent); text-decoration: none; }',
  ) &&
    page.includes('.detail-card a:hover {') &&
    page.includes('text-decoration: underline;'),
);
check(
  'a bare anchor in the facts pills no longer keeps the browser default',
  !page.includes('.detail-fact a {'),
);

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('all checks passed');
