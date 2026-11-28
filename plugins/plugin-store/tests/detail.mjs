// Detail-page Markdown is untrusted vendor text. These checks pin the two
// properties the renderer relies on: raw HTML never becomes a block, and a
// link only survives when it resolves to http(s).
//
//   node plugins/plugin-store/tests/detail.mjs
import { parseMarkdown, safeHref } from '../package/payload/web/detail.mjs';

let failures = 0;
function check(name, condition, detail) {
  if (condition) {
    console.log('ok   ' + name);
  } else {
    failures += 1;
    console.log('FAIL ' + name + (detail === undefined ? '' : ': ' + JSON.stringify(detail)));
  }
}

const blocks = (text, base) => parseMarkdown(text, base).blocks;

const kinds = blocks(
  '# Title\n\nA paragraph with **bold**.\n\n- one\n- two\n\n```sh\nnpm run build\n```\n\n> note\n\n---\n',
  'https://example.com/readme.md',
);
check(
  'headings, paragraphs, lists, code, quotes and rules parse',
  kinds.map((block) => block.type).join(',') === 'heading,paragraph,list,code,quote,rule',
  kinds.map((block) => block.type),
);
check('an ordered list is recognised', blocks('1. first\n2. second')[0].ordered === true);
check('the code fence keeps its body verbatim', kinds[3].text === 'npm run build');

const raw = blocks('<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>');
check(
  'raw HTML is text, never an HTML block',
  raw.length === 2 && raw.every((block) => block.type === 'paragraph') &&
    raw[0].text.includes('<script>'),
  raw,
);
check(
  'an image tag inside a paragraph stays text',
  raw[1].text.includes('<img src=x onerror=alert(1)>'),
);

const fenced = blocks('```\n<script>alert(1)</script>\n```');
check(
  'raw HTML inside a fence stays code text',
  fenced.length === 1 && fenced[0].type === 'code' &&
    fenced[0].text === '<script>alert(1)</script>',
  fenced,
);

check('https links are allowed', safeHref('https://example.com/a') === 'https://example.com/a');
check('http links are allowed for display', safeHref('http://example.com/a') === 'http://example.com/a');
check('javascript: is rejected', safeHref('javascript:alert(1)') === null);
check('data: is rejected', safeHref('data:text/html,<script>') === null);
check('file: is rejected', safeHref('file:///etc/passwd') === null);
check(
  'a relative link resolves against the detail URL',
  safeHref('./docs/usage.md', 'https://example.com/readme.md') === 'https://example.com/docs/usage.md',
);
check('a relative link without a base is rejected', safeHref('./docs') === null);

const long = Array.from({ length: 4001 }, (_, index) => 'line ' + index).join('\n');
check('a huge document is truncated', parseMarkdown(long).truncated === true);

const table = blocks('| a | b |\n| --- | --- |\n| 1 | 2 |');
check(
  'a Markdown table is left as paragraphs rather than half-rendered',
  table.every((block) => block.type === 'paragraph'),
  table.map((block) => block.type),
);

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('all checks passed');
