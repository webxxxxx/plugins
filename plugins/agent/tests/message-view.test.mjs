import assert from 'node:assert/strict';
import { toTranscriptMessages } from '../webxui/client/controller/message-view.mjs';

const view = toTranscriptMessages(
  [
    {
      role: 'system',
      content: '<skill_content name="wayfinder">\n<skill_instructions>SECRET_SKILL_BODY</skill_instructions>\n</skill_content>',
    },
    { role: 'user', content: '开始' },
    { role: 'assistant', content: '好的' },
  ],
  0,
  0,
  [],
  [],
  [],
);
assert.equal(view.some((message) => message.role === 'system'), false, 'system 消息不应进入正文');
assert.equal(view.some((message) => String(message.content).includes('SECRET_SKILL_BODY')), false);
const process = view.find((message) => message.process !== undefined);
assert.ok(process, '技能上下文应折叠进思考过程');
assert.ok(process.process.steps.some((step) => step.label.includes('wayfinder')));
assert.ok(process.process.steps.some((step) => String(step.output).includes('SECRET_SKILL_BODY')));
assert.equal(process.process.summary.includes('加载技能'), true);
const userIndex = view.findIndex((message) => message.role === 'user');
assert.ok(userIndex >= 0);
assert.ok(view.indexOf(process) > userIndex, '技能上下文应并入用户消息之后的思考过程');
assert.equal(
  view.some((message) => message.role === 'assistant' && message.content === '' && message.process !== undefined),
  false,
  '用户消息之前不应单独出现思考过程',
);
console.log('message-view skill folding test passed');
