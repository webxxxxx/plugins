import assert from 'node:assert/strict';
import { findFileMentions } from '../package/payload/web/agent-content-files.js';

const labels = (text, files) => findFileMentions(text, files).map((item) => item.label);

assert.deepEqual(labels('已写入 test.md。', ['test.md']), ['test.md']);
assert.deepEqual(labels('见 `report.md`', ['out/report.md']), ['report.md']);
assert.deepEqual(labels('见 `out/report.md`', ['out/report.md']), ['out/report.md']);
assert.deepEqual(labels('见 `a/dup.txt`', ['a/dup.txt', 'b/dup.txt']), ['a/dup.txt']);
assert.deepEqual(labels('见 `dup.txt`', ['a/dup.txt', 'b/dup.txt']), []);
assert.deepEqual(labels('cat-fishing.png', ['cat-fishing.svg']), []);
assert.deepEqual(labels('xcat-fishing.svg', ['cat-fishing.svg']), []);
assert.deepEqual(labels('cat-fishing.svg.bak', ['cat-fishing.svg']), []);

const multiple = findFileMentions('先写 test.md，再写 src/a.js。', ['test.md', 'src/a.js']);
assert.deepEqual(
  multiple.map((item) => [item.path, item.label]),
  [
    ['test.md', 'test.md'],
    ['src/a.js', 'src/a.js'],
  ],
);
for (const item of multiple) {
  assert.equal(
    '先写 test.md，再写 src/a.js。'.slice(item.start, item.end),
    item.label,
  );
}

console.log('content tests passed');
