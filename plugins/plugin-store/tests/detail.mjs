// Detail-page Markdown is untrusted vendor text. These checks pin the two
// properties the renderer relies on: raw HTML never becomes a block, and a
// link only survives when it resolves to http(s).
//
//   node plugins/plugin-store/tests/detail.mjs
import { parseMarkdown, safeHref, issuesUrl } from '../package/payload/web/detail.mjs';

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

const table = blocks('| a | b |\n| --- | --- |\n| 1 | `2` |');
check(
  'a GFM table becomes a table block',
  table.length === 1 &&
    table[0].type === 'table' &&
    table[0].header.join('|') === 'a|b' &&
    table[0].rows.length === 1 &&
    table[0].rows[0].join('|') === '1|`2`',
  table,
);
check(
  'a pipe without the separator stays a paragraph',
  blocks('| a | b |\n| 1 | 2 |').every((block) => block.type === 'paragraph'),
);

// The issue tracker link is derived from URLs the catalog already carries, so
// a plugin hosted in the monorepo and one in its own repo both land on the
// right repository without a per-plugin entry.
check(
  'a repository homepage points at its issues',
  issuesUrl('https://github.com/webxxxxx/plugins') === 'https://github.com/webxxxxx/plugins/issues',
);
check(
  'a subdirectory homepage keeps the repository root',
  issuesUrl('https://github.com/webxxxxx/plugins/tree/main/plugins/plugin-store') ===
    'https://github.com/webxxxxx/plugins/issues',
);
check(
  'the release download URL answers when there is no homepage',
  issuesUrl(null, 'https://github.com/webxxxxx/plugins/releases/download/v1/demo.spk') ===
    'https://github.com/webxxxxx/plugins/issues',
);
check(
  'the homepage wins over the download URL',
  issuesUrl('https://github.com/a/b/tree/main/x', 'https://github.com/c/d/releases/download/v1/x.spk') ===
    'https://github.com/a/b/issues',
);
check('a non-GitHub host gets no issues link', issuesUrl('https://gitee.com/x/y') === null);
check('a user page without a repository gets no issues link', issuesUrl('https://github.com/webxxxxx') === null);
check('no candidate means no issues link', issuesUrl() === null);
check('a relative or malformed candidate is ignored', issuesUrl('not a url', '/x/y') === null);

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('all checks passed');
