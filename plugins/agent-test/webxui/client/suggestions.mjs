// 从 assistant 的 suggest_next_steps 工具调用提取下一步建议，语义与旧版 agent.js 一致。
const MAX_ITEMS = 4;
const INTRO_MAX_WIDTH = 30;
const PROMPT_MAX_CHARS = 500;
const TEXT_MAX_CHARS = 30;

function clipWidth(value, maxWidth) {
  let output = "";
  let width = 0;
  for (const character of String(value ?? "")) {
    const next = character.codePointAt(0) >= 0x2e80 ? 2 : 1;
    if (width + next > maxWidth) return `${output}…`;
    output += character;
    width += next;
  }
  return output;
}

function clipText(value, maxChars) {
  const chars = [...String(value ?? "")];
  return chars.length > maxChars ? `${chars.slice(0, maxChars).join("")}…` : chars.join("");
}

function text(value) {
  return typeof value === "string" ? value.trim() : "";
}

function priority(value) {
  if (typeof value !== "number" || !Number.isFinite(value)) return null;
  return Math.round(Math.min(10, Math.max(0, value)) * 10) / 10;
}

function itemsFromArguments(raw) {
  let args = raw;
  if (typeof raw === "string") {
    try {
      args = JSON.parse(raw);
    } catch {
      return null;
    }
  }
  if (args === null || typeof args !== "object" || Array.isArray(args)) return null;
  const rawItems = args.items;
  if (!Array.isArray(rawItems) || rawItems.length < 2) return null;
  const items = [];
  for (const entry of rawItems) {
    if (entry === null || typeof entry !== "object" || Array.isArray(entry)) return null;
    const intro = text(entry.intro);
    const prompt = text(entry.prompt);
    const reason = text(entry.reason);
    const gain = text(entry.gain);
    const cost = text(entry.cost);
    const score = priority(entry.priority);
    if (intro === "" || prompt === "" || reason === "" || gain === "" || cost === "" || score === null) {
      return null;
    }
    items.push({
      intro: clipWidth(intro, INTRO_MAX_WIDTH),
      prompt: clipText(prompt, PROMPT_MAX_CHARS),
      reason: clipText(reason, TEXT_MAX_CHARS),
      gain: clipText(gain, TEXT_MAX_CHARS),
      cost: clipText(cost, TEXT_MAX_CHARS),
      priority: score,
    });
  }
  items.sort((left, right) => right.priority - left.priority);
  return items.slice(0, MAX_ITEMS);
}

export function latestSuggestionCall(messages) {
  const list = Array.isArray(messages) ? messages : [];
  let lastUser = -1;
  for (let index = list.length - 1; index >= 0; index -= 1) {
    if (list[index]?.role === "user") {
      lastUser = index;
      break;
    }
  }
  if (lastUser < 0) return null;
  for (let index = list.length - 1; index > lastUser; index -= 1) {
    const message = list[index];
    if (message?.role !== "assistant" || !Array.isArray(message.tool_calls)) continue;
    for (let callIndex = message.tool_calls.length - 1; callIndex >= 0; callIndex -= 1) {
      const call = message.tool_calls[callIndex];
      if (call?.name !== "suggest_next_steps") continue;
      const items = itemsFromArguments(call.arguments);
      if (!items) return null;
      return {
        callId: String(call.id || `${index}-${callIndex}`),
        items,
      };
    }
  }
  return null;
}
