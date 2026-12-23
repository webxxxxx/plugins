// 交互状态存储单测：unsubmitted 选择跨实例（刷新）恢复、分页窗口裁剪与已答 metadata 重放。
import assert from 'node:assert/strict';
import { createInteractionStore } from '../webxui/client/extensions/interaction-store.mjs';

class FakeStorage {
  constructor() {
    this.data = new Map();
  }
  getItem(key) {
    return this.data.has(key) ? this.data.get(key) : null;
  }
  setItem(key, value) {
    this.data.set(key, String(value));
  }
  removeItem(key) {
    this.data.delete(key);
  }
}

globalThis.localStorage = new FakeStorage();
const query = {
  sessionId: 's1',
  kind: 'question',
  interactionId: 'q1',
  sourceMessageIndex: 1,
};
const assistant = { role: 'assistant', content: 'question' };
const user = { role: 'user', content: 'hi' };

const first = createInteractionStore();
first.toggle(query, 'a', true);
first.toggle(query, 'b', true);
assert.deepEqual(first.collectResponses('s1'), [
  {
    kind: 'question',
    interactionId: 'q1',
    sourceMessageIndex: 1,
    selected: ['a', 'b'],
  },
]);
assert.ok(globalThis.localStorage.getItem('agent.interactions.pending.v1'));

// 模拟页面重载：新实例从 localStorage 恢复未提交选择。
const second = createInteractionStore();
assert.deepEqual(second.selectionFor(query), ['a', 'b']);
second.applyMessages('s1', [user, assistant], 0);
assert.deepEqual(second.selectionFor(query), ['a', 'b']);
// 加载的窗口只包含更早消息时保留；来源已不在窗口（rewind/删除）才裁剪。
second.applyMessages('s1', [assistant], 2);
assert.deepEqual(second.selectionFor(query), ['a', 'b']);
second.applyMessages('s1', [assistant], 0);
assert.deepEqual(second.selectionFor(query), []);
assert.equal(globalThis.localStorage.getItem('agent.interactions.pending.v1'), null);

// 提交成功后立即锁定并清掉 pending；重载后由用户消息 metadata 重建已答状态。
const third = createInteractionStore();
third.toggle(query, 'a', false);
third.markAnswered('s1', [
  { kind: 'question', interactionId: 'q1', sourceMessageIndex: 1, selected: ['a'] },
]);
assert.equal(globalThis.localStorage.getItem('agent.interactions.pending.v1'), null);
const fourth = createInteractionStore();
assert.deepEqual(fourth.selectionFor(query), []);
const answeredMessages = [
  user,
  assistant,
  {
    role: 'user',
    content: '[交互选择]',
    interaction_responses: [
      { kind: 'question', interactionId: 'q1', sourceMessageIndex: 1, selected: ['a'] },
    ],
  },
];
fourth.applyMessages('s1', answeredMessages, 0);
assert.deepEqual(fourth.answerFor(query).selected, ['a']);
assert.equal(fourth.isAnswered(query), true);
assert.deepEqual(fourth.collectResponses('s1'), []);

// 重载时，已答 metadata 优先于旧的未提交选择。
const fifth = createInteractionStore();
fifth.toggle(query, 'b', false);
const sixth = createInteractionStore();
assert.deepEqual(sixth.selectionFor(query), ['b']);
sixth.applyMessages('s1', answeredMessages, 0);
assert.deepEqual(sixth.selectionFor(query), []);
assert.equal(sixth.answerFor(query).selected[0], 'a');

console.log('interaction store tests passed');
