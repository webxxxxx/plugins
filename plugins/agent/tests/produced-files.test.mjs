import assert from 'node:assert/strict';
import {
  existingTurnFiles,
  turnFilesFromCalls,
} from '../package/payload/web/extensions/produced-files/index.js';
import { createTurnFileActions } from '../package/payload/web/agent-extensions-context.js';

const calls = [
  { name: 'write_file', arguments: JSON.stringify({ path: 'D:/work/imgprobe.ps1' }) },
  { name: 'edit_file', arguments: { path: 'D:/work/readme.md' } },
  {
    name: 'tools_call',
    arguments: JSON.stringify({
      name: 'webxui.svelte_file_write',
      arguments: JSON.stringify({
        workspace: 'D:/test',
        kind: 'page',
        name: 'home',
        source: '<div />',
      }),
    }),
  },
  {
    name: 'batch',
    arguments: {
      calls: [
        {
          name: 'tools_call',
          arguments: {
            name: 'webxui.svelte_file_write',
            arguments: {
              workspace: 'D:\\test\\',
              kind: 'component',
              name: 'Card',
              source: '<div />',
            },
          },
        },
        { name: 'write_file', arguments: { path: 'D:/test/notes.txt' } },
      ],
    },
  },
  {
    name: 'tools_call',
    arguments: { name: 'webxui.svelte_file_read', arguments: { workspace: 'D:/test', name: 'home' } },
  },
  {
    name: 'tools_call',
    arguments: { name: 'webxui.wb_requirements_get', arguments: { project_id: 'p1' } },
  },
];

assert.deepEqual(turnFilesFromCalls(calls), [
  'D:/work/imgprobe.ps1',
  'D:/work/readme.md',
  'D:/test/webxui/pages/home.svelte',
  'D:/test/webxui/components/Card.svelte',
  'D:/test/notes.txt',
]);

const paths = ['D:/work/imgprobe.ps1', 'D:/test/webxui/pages/home.svelte'];
assert.deepEqual(await existingTurnFiles(paths), paths);
assert.deepEqual(
  await existingTurnFiles(paths, async (path) => !path.endsWith('.ps1')),
  ['D:/test/webxui/pages/home.svelte'],
);
assert.deepEqual(
  await existingTurnFiles(paths, async (path) => {
    if (path.endsWith('.ps1')) throw new Error('probe failed');
    return true;
  }),
  paths,
);

const invokes = [];
const actions = createTurnFileActions(
  {
    async invoke(name, args) {
      invokes.push({ name, args });
      return JSON.stringify({ exists: false });
    },
  },
  { sessionId: 'session-1', workspace: 'D:/test' },
  () => {},
  () => {},
);
assert.equal(await actions.fileExists('D:/test/imgprobe.ps1'), false);
assert.deepEqual(invokes, [
  {
    name: 'file_exists',
    args: { path: 'D:/test/imgprobe.ps1', session_id: 'session-1', workspace: 'D:/test' },
  },
]);
const failed = createTurnFileActions(
  { async invoke() { throw new Error('capability missing'); } },
  { sessionId: 'session-1', workspace: 'D:/test' },
  () => {},
  () => {},
);
assert.equal(await failed.fileExists('D:/test/home.svelte'), true);

console.log('produced-files wrapper and existence test passed');
