// 内置交互扩展：受控 question 围栏 -> 单选/多选控件。
// 选择结果由核心 InteractionStateStore 保存，下一轮 chat 只携带选择结果。

const MAX_ID = 64;
const MAX_TITLE = 300;
const MAX_DESCRIPTION = 1000;
const MAX_OPTION_LABEL = 2000;
const MAX_OPTIONS = 50;
const MAX_FREE_TEXT = 4000;
const SLUG = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const OPTION_SLUG = /^[A-Za-z0-9][A-Za-z0-9_.+-]{0,63}$/;

function cleanText(value, max) {
  return (
    typeof value === 'string' &&
    value.trim().length > 0 &&
    [...value].length <= max &&
    !/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/.test(value)
  );
}

function parseRecommendation(raw, options, multiple) {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const keys = Object.keys(raw);
  if (keys.length !== 1 || keys[0] !== 'selected') return null;
  if (!Array.isArray(raw.selected) || raw.selected.length === 0) return null;
  if (!multiple && raw.selected.length !== 1) return null;
  const known = new Set(options.map((option) => option.id));
  const seen = new Set();
  const selected = [];
  for (const id of raw.selected) {
    if (typeof id !== 'string' || !known.has(id) || seen.has(id)) return null;
    seen.add(id);
    selected.push(id);
  }
  return { selected };
}

function parseQuestion(code) {
  let raw;
  try {
    raw = JSON.parse(code);
  } catch {
    return null;
  }
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const keys = Object.keys(raw);
  if (
    keys.some(
      (key) =>
        !['id', 'title', 'description', 'multiple', 'options', 'recommendation'].includes(key),
    )
  ) {
    return null;
  }
  if (!SLUG.test(raw.id ?? '') || !cleanText(raw.title, MAX_TITLE)) return null;
  if (
    raw.description !== undefined &&
    raw.description !== null &&
    !cleanText(raw.description, MAX_DESCRIPTION)
  ) {
    return null;
  }
  if (raw.multiple !== undefined && typeof raw.multiple !== 'boolean') return null;
  if (!Array.isArray(raw.options) || raw.options.length < 1 || raw.options.length > MAX_OPTIONS) {
    return null;
  }
  const seen = new Set();
  const options = [];
  for (const option of raw.options) {
    if (!option || typeof option !== 'object' || Array.isArray(option)) return null;
    if (Object.keys(option).some((key) => !['id', 'label'].includes(key))) return null;
    if (!OPTION_SLUG.test(option.id ?? '') || !cleanText(option.label, MAX_OPTION_LABEL)) return null;
    if (seen.has(option.id)) return null;
    seen.add(option.id);
    options.push({ id: option.id, label: option.label });
  }
  const multiple = raw.multiple === true;
  return {
    id: raw.id,
    title: raw.title,
    description: raw.description ?? null,
    multiple,
    options,
    recommendation: parseRecommendation(raw.recommendation, options, multiple),
  };
}

function optionLetter(index) {
  let value = Number(index);
  let letters = '';
  while (value >= 0) {
    letters = String.fromCharCode(65 + (value % 26)) + letters;
    value = Math.floor(value / 26) - 1;
  }
  return letters;
}

function summarizeAnswers(definition, selected, meta = {}) {
  const chosen = new Set(Array.isArray(selected) ? selected.map(String) : []);
  const letters = definition.options
    .map((option, index) => (chosen.has(option.id) ? optionLetter(index) : ''))
    .join('');
  const freeText = String(meta.freeText ?? '').trim();
  const questionNumber = Number.isInteger(meta.ordinal) && meta.ordinal > 0 ? meta.ordinal : 1;
  const parts = [];
  if (letters) parts.push(letters);
  if (freeText) {
    const clipped = freeText.length > 80 ? `${freeText.slice(0, 80)}…` : freeText;
    parts.push(`自由填写：${clipped}`);
  }
  return `Q${questionNumber}:${parts.join('；') || '未选择'}`;
}

function questionNumberIn(root) {
  if (!root || typeof root.querySelectorAll !== 'function') return 1;
  return root.querySelectorAll('.agent-question').length + 1;
}

export default {
  activate(context) {
    const store = context.interactions.store;
    return context.interactions.register({
      kind: 'question',
      matches(unit) {
        return unit.kind === 'fence' && unit.lang === 'question';
      },
      parse: parseQuestion,
      summarize(definition, selected, meta) {
        return summarizeAnswers(definition, selected, meta);
      },
      render(definition, renderContext) {
        const sessionId = renderContext.sessionId ?? '';
        const sourceMessageIndex = Number.isInteger(renderContext.sourceMessageIndex)
          ? renderContext.sourceMessageIndex
          : -1;
        const query = {
          sessionId,
          kind: 'question',
          interactionId: definition.id,
          sourceMessageIndex,
        };
        const pendingSelection = sourceMessageIndex < 0 && !renderContext.readOnly;
        const readOnly =
          Boolean(renderContext.readOnly) ||
          sourceMessageIndex < 0 ||
          Boolean(renderContext.signal?.aborted);

        const wrapper = document.createElement('div');
        wrapper.className = 'agent-interaction agent-question';
        wrapper.dataset.interactionKind = 'question';
        wrapper.dataset.interactionId = definition.id;
        if (sourceMessageIndex >= 0) {
          wrapper.dataset.sourceMessageIndex = String(sourceMessageIndex);
        }
        wrapper.classList.toggle('is-readonly', readOnly);

        const titleRow = document.createElement('div');
        titleRow.className = 'agent-question-title-row';
        const number = document.createElement('span');
        number.className = 'agent-question-number';
        const ordinal =
          Number.isInteger(renderContext.ordinal) && renderContext.ordinal > 0
            ? renderContext.ordinal
            : questionNumberIn(renderContext.root);
        number.textContent = `Q${ordinal}`;
        const title = document.createElement('div');
        title.className = 'agent-question-title';
        title.textContent = definition.title;
        const mode = document.createElement('span');
        mode.className = 'agent-question-mode';
        mode.textContent = definition.multiple ? '（多选）' : '（单选）';
        title.append(mode);
        titleRow.append(number, title);
        wrapper.append(titleRow);
        if (definition.description) {
          const description = document.createElement('div');
          description.className = 'agent-question-description';
          description.textContent = definition.description;
          wrapper.append(description);
        }

        const list = document.createElement('div');
        list.className = 'agent-question-options';
        const controls = new Map();
        const recommended = new Set(
          Array.isArray(definition.recommendation?.selected)
            ? definition.recommendation.selected
            : [],
        );
        for (const [optionIndex, option] of definition.options.entries()) {
          const label = document.createElement('label');
          label.className = 'agent-question-option';
          const input = document.createElement('input');
          input.type = definition.multiple ? 'checkbox' : 'radio';
          input.name = `agent-question-${sourceMessageIndex}-${definition.id}`;
          input.value = option.id;
          input.dataset.optionId = option.id;
          const key = document.createElement('span');
          key.className = 'agent-question-option-key';
          key.textContent = optionLetter(optionIndex);
          const text = document.createElement('span');
          text.className = 'agent-question-label';
          text.textContent = option.label;
          label.append(input, key, text);
          if (recommended.has(option.id)) {
            const badge = document.createElement('span');
            badge.className = 'agent-question-option-badge';
            badge.textContent = '推荐';
            label.append(badge);
          }
          list.append(label);
          controls.set(option.id, input);
          input.addEventListener('change', () => {
            if (readOnly || store.isAnswered(query)) {
              sync();
              return;
            }
            store.toggle(query, option.id, definition.multiple);
          });
        }
        wrapper.append(list);

        const custom = document.createElement('label');
        custom.className = 'agent-question-custom';
        const hint = document.createElement('span');
        hint.className = 'agent-question-custom-hint';
        hint.textContent = '也可以不选，直接填写自己的想法';
        const freeText = document.createElement('textarea');
        freeText.className = 'agent-question-free-text';
        freeText.rows = 2;
        freeText.maxLength = MAX_FREE_TEXT;
        freeText.placeholder = '不选上面的选项也可以，直接写下你的想法';
        freeText.setAttribute('aria-label', `Q${ordinal} 自由填写`);
        custom.append(hint, freeText);
        wrapper.append(custom);
        freeText.addEventListener('input', () => {
          if (readOnly || store.isAnswered(query)) {
            sync();
            return;
          }
          store.setFreeText(query, freeText.value);
        });

        function sync() {
          const answer = store.answerFor(query);
          const selected = answer ? answer.selected : store.selectionFor(query);
          const text = answer ? answer.freeText ?? '' : store.textFor(query);
          const answered = Boolean(answer);
          wrapper.classList.toggle('is-answered', answered);
          for (const [id, input] of controls) {
            const checked = selected.includes(id);
            input.checked = checked;
            input.disabled =
              readOnly || answered || Boolean(renderContext.signal?.aborted);
            input.closest('.agent-question-option')?.classList.toggle('selected', checked);
          }
          if (freeText.value !== text) freeText.value = text;
          freeText.disabled =
            readOnly || answered || Boolean(renderContext.signal?.aborted);
        }

        const unsubscribe = store.subscribe(() => {
          if (!wrapper.isConnected) {
            unsubscribe();
            return;
          }
          sync();
        });
        renderContext.signal?.addEventListener(
          'abort',
          () => {
            unsubscribe();
            wrapper.classList.add('is-cancelled');
          },
          { once: true },
        );
        sync();
        return wrapper;
      },
    });
  },
};
