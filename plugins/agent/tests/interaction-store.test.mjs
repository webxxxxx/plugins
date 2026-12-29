import assert from 'node:assert/strict';
import { createInteractionStore } from '../package/payload/web/agent-interaction-store.js';

const storage = new Map();
const previous = globalThis.localStorage;
globalThis.localStorage = {
  getItem(key) {
    return storage.has(key) ? storage.get(key) : null;
  },
  setItem(key, value) {
    storage.set(key, String(value));
  },
  removeItem(key) {
    storage.delete(key);
  },
};

try {
  const query = {
    sessionId: 's1',
    kind: 'question',
    interactionId: 'deploy',
    sourceMessageIndex: 2,
  };
  const store = createInteractionStore();

  store.setFreeText(query, '  先做小范围验证  ');
  assert.deepEqual(store.collectResponses('s1'), [
    {
      kind: 'question',
      interactionId: 'deploy',
      sourceMessageIndex: 2,
      selected: [],
      freeText: '先做小范围验证',
    },
  ]);
  assert.equal(store.hasPendingSelections('s1'), true);

  store.toggle(query, 'staging', false);
  assert.deepEqual(store.collectResponses('s1')[0].selected, ['staging']);
  assert.equal(store.collectResponses('s1')[0].freeText, '先做小范围验证');
  store.toggle(query, 'staging', false);
  assert.deepEqual(store.collectResponses('s1')[0].selected, []);
  assert.equal(store.collectResponses('s1')[0].freeText, '先做小范围验证');

  store.setFreeText(query, '   ');
  assert.deepEqual(store.collectResponses('s1'), []);

  const persisted = {
    sessionId: 's1',
    kind: 'question',
    interactionId: 'persisted',
    sourceMessageIndex: 3,
  };
  store.setFreeText(persisted, '保留换行\n以及草稿');
  const restored = createInteractionStore();
  assert.equal(restored.textFor(persisted), '保留换行\n以及草稿');
  assert.deepEqual(restored.collectResponses('s1'), [
    {
      kind: 'question',
      interactionId: 'persisted',
      sourceMessageIndex: 3,
      selected: [],
      freeText: '保留换行\n以及草稿',
    },
  ]);

  restored.markAnswered('s1', restored.collectResponses('s1'));
  assert.equal(restored.isAnswered(persisted), true);
  assert.equal(restored.answerFor(persisted).freeText, '保留换行\n以及草稿');
  restored.setFreeText(persisted, '不应写回');
  assert.equal(restored.answerFor(persisted).freeText, '保留换行\n以及草稿');
  assert.deepEqual(restored.collectResponses('s1'), []);

  const answered = createInteractionStore();
  answered.applyMessages(
    's2',
    [
      {
        role: 'user',
        interaction_responses: [
          {
            kind: 'question',
            interactionId: 'direct',
            sourceMessageIndex: 0,
            selected: [],
            freeText: '只填文字',
          },
        ],
      },
    ],
    0,
  );
  assert.equal(answered.isAnswered({
    sessionId: 's2',
    kind: 'question',
    interactionId: 'direct',
    sourceMessageIndex: 0,
  }), true);
  assert.equal(answered.answerFor({
    sessionId: 's2',
    kind: 'question',
    interactionId: 'direct',
    sourceMessageIndex: 0,
  }).freeText, '只填文字');
} finally {
  if (previous === undefined) delete globalThis.localStorage;
  else globalThis.localStorage = previous;
}

console.log('agent interaction store free-text test passed');
