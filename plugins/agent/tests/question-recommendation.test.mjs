// Agent question 推荐解析/渲染回归测试，可直接 node 运行，无需构建。
import assert from 'node:assert/strict';
import questionExtension from '../package/payload/web/extensions/question/index.js';

const toggles = [];
const store = {
  selectionFor: () => [],
  textFor: () => '',
  answerFor: () => null,
  isAnswered: () => false,
  toggle: (...args) => toggles.push(args),
  setFreeText: () => {},
  subscribe: () => () => {},
};

let registered = null;
questionExtension.activate({
  interactions: {
    store,
    register(definition) {
      registered = definition;
      return () => {};
    },
  },
});
assert.ok(registered, 'question extension registers');
const { parse, render } = registered;

function questionJson(extra = {}) {
  return JSON.stringify({
    id: 'deploy',
    title: '选择部署方式',
    options: [
      { id: 'docker', label: 'Docker 部署' },
      { id: 'native', label: '原生二进制' },
    ],
    ...extra,
  });
}

const validSingle = parse(questionJson({ recommendation: { selected: ['docker'] } }));
assert.ok(validSingle, 'single recommendation question parses');
assert.deepEqual(validSingle.recommendation, { selected: ['docker'] });

const validMulti = parse(
  questionJson({
    multiple: true,
    recommendation: { selected: ['docker', 'native'] },
  }),
);
assert.ok(validMulti, 'multi recommendation question parses');
assert.deepEqual(validMulti.recommendation, { selected: ['docker', 'native'] });

const oneMulti = parse(
  questionJson({ multiple: true, recommendation: { selected: ['native'] } }),
);
assert.ok(oneMulti, 'multi recommendation with one option parses');
assert.deepEqual(oneMulti.recommendation, { selected: ['native'] });

for (const recommendation of [
  undefined,
  null,
  'docker',
  ['docker'],
  {},
  { selected: [] },
  { selected: 'docker' },
  { selected: ['missing'] },
  { selected: ['docker', 'docker'] },
  { selected: ['docker', 1] },
  { selected: ['docker'], extra: true },
  { ids: ['docker'] },
]) {
  const parsed = parse(
    questionJson(recommendation === undefined ? {} : { recommendation }),
  );
  assert.ok(parsed, `question kept for ${JSON.stringify(recommendation)}`);
  assert.equal(parsed.recommendation, null, `invalid recommendation ignored: ${JSON.stringify(recommendation)}`);
}

const tooManySingle = parse(
  questionJson({ recommendation: { selected: ['docker', 'native'] } }),
);
assert.ok(tooManySingle, 'question with too many single picks is kept');
assert.equal(tooManySingle.recommendation, null);

const emptyMulti = parse(
  questionJson({ multiple: true, recommendation: { selected: [] } }),
);
assert.ok(emptyMulti, 'question with empty multi picks is kept');
assert.equal(emptyMulti.recommendation, null);

assert.equal(parse(questionJson({ extra: true })), null, 'unknown top-level field still drops the question');

const longOptionLabel = `${'工具'.repeat(160)}A`;
assert.equal(longOptionLabel.length, 321);
const longOptionQuestion = parse(
  questionJson({
    id: 'effect-declaration',
    options: [
      { id: 'per-tool', label: longOptionLabel },
      { id: 'all-write', label: '全部写操作' },
    ],
    recommendation: { selected: ['per-tool'] },
  }),
);
assert.ok(longOptionQuestion, '321-character option label parses');
assert.equal(longOptionQuestion.options[0].label, longOptionLabel);
assert.deepEqual(longOptionQuestion.recommendation, { selected: ['per-tool'] });

const dottedOptionQuestion = parse(
  questionJson({
    id: 'version',
    options: [
      { id: '0.2.0', label: '0.2.0' },
      { id: '0.1.4', label: '0.1.4' },
      { id: 'changelog+comment', label: 'changelog+comment' },
      { id: 'SpecOnly', label: 'SpecOnly' },
    ],
    recommendation: { selected: ['0.2.0'] },
  }),
);
assert.ok(dottedOptionQuestion, 'dotted, plus, and uppercase option ids parse');
assert.deepEqual(
  dottedOptionQuestion.options.map((option) => option.id),
  ['0.2.0', '0.1.4', 'changelog+comment', 'SpecOnly'],
);
assert.deepEqual(dottedOptionQuestion.recommendation, { selected: ['0.2.0'] });

const emojiLabel = '😀'.repeat(1001);
assert.ok(emojiLabel.length > 2000 && [...emojiLabel].length < 2000);
const emojiQuestion = parse(
  questionJson({
    id: 'emoji-label',
    options: [{ id: 'emoji', label: emojiLabel }],
    recommendation: { selected: ['emoji'] },
  }),
);
assert.ok(emojiQuestion, 'label length is counted in Unicode code points like the Agent core');
assert.equal(emojiQuestion.options[0].label, emojiLabel);

function createFakeDocument() {
  return {
    createElement(tag) {
      const classes = new Set();
      const element = {
        tagName: String(tag).toUpperCase(),
        children: [],
        parent: null,
        dataset: {},
        attributes: {},
        listeners: {},
        textContent: '',
        value: '',
        checked: false,
        disabled: false,
        isConnected: true,
        classList: {
          add(name) {
            classes.add(name);
          },
          contains(name) {
            return classes.has(name);
          },
          toggle(name, force) {
            const enabled = force === undefined ? !classes.has(name) : Boolean(force);
            if (enabled) classes.add(name);
            else classes.delete(name);
            return enabled;
          },
        },
        append(...nodes) {
          for (const node of nodes) {
            node.parent = element;
            element.children.push(node);
          }
        },
        setAttribute(name, value) {
          element.attributes[name] = String(value);
        },
        addEventListener(type, handler) {
          (element.listeners[type] ??= []).push(handler);
        },
        closest(selector) {
          let node = element;
          while (node) {
            if (selector.startsWith('.') && node.classList.contains(selector.slice(1))) return node;
            node = node.parent;
          }
          return null;
        },
        get className() {
          return [...classes].join(' ');
        },
        set className(value) {
          classes.clear();
          for (const name of String(value).split(/\s+/).filter(Boolean)) classes.add(name);
        },
      };
      return element;
    },
  };
}

function findAll(node, className) {
  const found = node.classList.contains(className) ? [node] : [];
  for (const child of node.children) found.push(...findAll(child, className));
  return found;
}

const previousDocument = globalThis.document;
globalThis.document = createFakeDocument();
try {
  const renderContext = {
    sessionId: 's1',
    sourceMessageIndex: 2,
    ordinal: 1,
    root: null,
    readOnly: false,
  };
  const single = render(validSingle, renderContext);
  const labels = findAll(single, 'agent-question-option');
  assert.equal(labels.length, 2);
  const singleBadges = labels.map((label) => findAll(label, 'agent-question-option-badge'));
  assert.equal(singleBadges[0].length, 1);
  assert.equal(singleBadges[0][0].textContent, '推荐');
  assert.equal(singleBadges[1].length, 0);
  const inputs = labels.map((label) => label.children.find((child) => child.tagName === 'INPUT'));
  assert.equal(inputs.every((input) => input && input.checked === false), true);
  assert.equal(toggles.length, 0, 'recommendation must not auto-select');

  const multi = render(validMulti, renderContext);
  const multiLabels = findAll(multi, 'agent-question-option');
  assert.deepEqual(
    multiLabels.map((label) =>
      findAll(label, 'agent-question-option-badge').map((badge) => badge.textContent),
    ),
    [['推荐'], ['推荐']],
  );

  const plain = render(parse(questionJson()), renderContext);
  assert.equal(findAll(plain, 'agent-question-option-badge').length, 0);
  assert.equal(renderContext.readOnly, false);

  const longOption = render(longOptionQuestion, { ...renderContext, ordinal: 2 });
  assert.equal(findAll(longOption, 'agent-question').length, 1);
  const longOptionLabels = findAll(longOption, 'agent-question-label');
  assert.equal(longOptionLabels[0].textContent, longOptionLabel);
  assert.equal(findAll(longOption, 'agent-question-option-badge').length, 1);

  const dottedOption = render(dottedOptionQuestion, { ...renderContext, ordinal: 3 });
  assert.equal(findAll(dottedOption, 'agent-question').length, 1);
  assert.deepEqual(
    findAll(dottedOption, 'agent-question-label').map((label) => label.textContent),
    ['0.2.0', '0.1.4', 'changelog+comment', 'SpecOnly'],
  );
} finally {
  if (previousDocument === undefined) delete globalThis.document;
  else globalThis.document = previousDocument;
}

console.log('agent question recommendation test passed');
