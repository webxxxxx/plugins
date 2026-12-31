import assert from 'node:assert/strict';
import { renderMarkdown } from '../package/payload/web/deck-markdown.js';

const html = renderMarkdown([
  '# 标题',
  '',
  '正文包含 **粗体**、*斜体*、`行内代码` 和 [链接](https://example.com/a?x=1&y=2)。',
  '',
  '- 项一',
  '  - 嵌套项',
  '- 项二',
  '',
  '1. 第一',
  '2. 第二',
  '',
  '> 引用内容',
  '',
  '| 名称 | 值 |',
  '| --- | ---: |',
  '| a | 1 |',
  '',
  '```rust',
  'fn main() { println!("hi"); }',
  '```',
].join('\n'));

assert.match(html, /<h1>标题<\/h1>/);
assert.match(html, /<strong>粗体<\/strong>/);
assert.match(html, /<em>斜体<\/em>/);
assert.match(html, /<code>行内代码<\/code>/);
assert.match(html, /<a href="https:\/\/example\.com\/a\?x=1&amp;y=2" target="_blank" rel="noopener noreferrer">链接<\/a>/);
assert.match(html, /<ul class="md-list"><li>项一<ul class="md-list"><li>嵌套项<\/li><\/ul><\/li><li>项二<\/li><\/ul>/);
assert.match(html, /<ol class="md-list"><li>第一<\/li><li>第二<\/li><\/ol>/);
assert.match(html, /<blockquote><p>引用内容<\/p><\/blockquote>/);
assert.match(html, /<table><thead><tr><th>名称<\/th><th style="text-align:right">值<\/th><\/tr><\/thead>/);
assert.match(html, /<div class="md-code-block">.*<span class="md-code-lang">rust<\/span>.*<button type="button" class="md-copy"/);
assert.match(html, /<code><span class="md-tok-keyword">fn<\/span> main\(\) \{ println!\(<span class="md-tok-string">&quot;hi&quot;<\/span>\); \}<\/code>/);

const xss = renderMarkdown('<script>alert(1)</script>\n\n[bad](javascript:alert(1)) [ok](https://example.com)\n\n![img](javascript:alert(1))');
assert.ok(!xss.includes('<script>'));
assert.match(xss, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/);
assert.ok(!xss.includes('href="javascript:'));
assert.ok(!xss.includes('src="javascript:'));
assert.match(xss, /<a href="https:\/\/example\.com"/);

const unfinished = renderMarkdown('```python\nprint(1)\n');
assert.match(unfinished, /<pre><code>print\(<span class="md-tok-number">1<\/span>\)\n<\/code><\/pre>/);

const openTasks = renderMarkdown(
  ['- [ ] 未完成', '  - [ ] 嵌套未完成', '- [x] 已完成', '', '> - [ ] 引用内未完成'].join('\n'),
);
assert.equal((openTasks.match(/<input type="checkbox" disabled>/g) ?? []).length, 3);
assert.equal((openTasks.match(/<input type="checkbox" disabled checked>/g) ?? []).length, 1);
assert.match(openTasks, /<li><input type="checkbox" disabled> 未完成/);
assert.match(openTasks, /<li><input type="checkbox" disabled checked> 已完成/);
assert.match(openTasks, /<blockquote><ul class="md-list"><li><input type="checkbox" disabled> 引用内未完成/);

const closedTasks = renderMarkdown(
  ['- [ ] 未完成', '  - [ ] 嵌套未完成', '- [x] 已完成', '', '> - [ ] 引用内未完成'].join('\n'),
  { forceTaskChecked: true },
);
assert.equal((closedTasks.match(/<input type="checkbox" disabled checked>/g) ?? []).length, 4);
assert.doesNotMatch(closedTasks, /<input type="checkbox" disabled>/);
assert.match(closedTasks, /<li><input type="checkbox" disabled checked> 未完成/);
assert.match(closedTasks, /<blockquote><ul class="md-list"><li><input type="checkbox" disabled checked> 引用内未完成/);
assert.equal(
  (renderMarkdown('- [ ] 仍未勾选', { forceTaskChecked: false }).match(/<input type="checkbox" disabled>/g) ?? [])
    .length,
  1,
);
console.log('markdown tests passed');
