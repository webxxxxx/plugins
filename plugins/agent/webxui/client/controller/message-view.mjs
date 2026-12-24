// 会话消息/附件/本地命令的纯视图变换，供 controller 与单元测试复用。
import { getExtensionBridge } from "../extensions/bridge.mjs";

export function parseJson(value) {
  if (typeof value !== "string") return value ?? null;
  try {
    return JSON.parse(value);
  } catch {
    return null;
  }
}

export function textOf(value) {
  return typeof value === "string" ? value : value === null || value === undefined ? "" : String(value);
}

export function errorMessage(cause) {
  if (!(cause instanceof Error)) return String(cause);
  const inner = cause.cause;
  if (inner instanceof Error && inner.message !== "") return inner.message;
  return cause.message;
}

function toolResultText(content) {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) {
    return content
      .map((part) => {
        if (typeof part === "string") return part;
        if (part !== null && typeof part === "object") {
          const value = part.text ?? part.content ?? "";
          return typeof value === "string" ? value : textOf(value);
        }
        return textOf(part);
      })
      .filter((text) => text !== "")
      .join("\n");
  }
  if (content === null || content === undefined) return "";
  if (typeof content === "object") {
    try {
      return JSON.stringify(content);
    } catch {
      return textOf(content);
    }
  }
  return String(content);
}

function messageParts(message, toolOutputs = new Map()) {
  if (message === null || typeof message !== "object") {
    return { content: textOf(message), reasoning: "", toolCalls: [], producedFiles: [] };
  }
  const content =
    typeof message.content === "string"
      ? message.content
      : message.tool_call_id !== undefined
        ? textOf(message.content ?? "[tool result]")
        : "";
  const reasoning = Array.isArray(message.reasoning)
    ? message.reasoning.map(textOf).join("\n")
    : textOf(message.reasoning);
  const toolCalls = Array.isArray(message.tool_calls)
    ? message.tool_calls.flatMap((call) => {
        if (call === null || typeof call !== "object") return [];
        const name = textOf(call.name);
        if (name === "" || name === "suggest_next_steps") return [];
        const id = textOf(call.id);
        return [
          {
            id,
            name,
            arguments:
              typeof call.arguments === "string"
                ? call.arguments
                : JSON.stringify(call.arguments ?? {}),
            output: id === "" ? "" : toolOutputs.get(id) ?? "",
          },
        ];
      })
    : [];
  const producedFiles = [];
  for (const call of toolCalls) {
    if (call.name !== "write_file" && call.name !== "edit_file") continue;
    try {
      const args = JSON.parse(call.arguments);
      const path = typeof args?.path === "string" ? args.path.trim() : "";
      if (path === "" || producedFiles.some((item) => item.path === path)) continue;
      const parts = path.replaceAll("\\", "/").split("/");
      producedFiles.push({ name: parts.at(-1) || path, path });
    } catch {
      // 工具参数不是合法 JSON 时无法提取产出文件，保留工具调用展示即可。
    }
  }
  return { content, reasoning, toolCalls, producedFiles };
}

function transcriptAttachments(value) {
  if (!Array.isArray(value)) return [];
  return value.flatMap((item) => {
    if (item === null || typeof item !== "object") return [];
    const name = textOf(item.name);
    if (name === "") return [];
    return [
      {
        name,
        path: textOf(item.path),
        mime: textOf(item.mime),
        kind: textOf(item.kind),
        size: Number.isFinite(Number(item.size)) ? Number(item.size) : 0,
      },
    ];
  });
}

function userDisplayContent(record, rawContent, turn, userPrompts, messages, offset) {
  const responses = Array.isArray(record.interaction_responses)
    ? record.interaction_responses
    : [];
  if (responses.length === 0) return rawContent;
  let summary = "";
  const bridge = getExtensionBridge();
  if (bridge !== null) {
    try {
      summary = bridge.interactions
        .describeResponses(responses, messages, offset)
        .map((item) => textOf(item.summary))
        .filter((item) => item !== "")
        .join("；");
    } catch {
      summary = "";
    }
  }
  if (summary === "") {
    summary = responses
      .map((response) =>
        Array.isArray(response?.selected)
          ? response.selected.map((item) => textOf(item)).join("、")
          : "",
      )
      .filter((item) => item !== "")
      .join("；");
  }
  const original = textOf(Array.isArray(userPrompts) ? userPrompts[turn - 1] : "").trim();
  const chosen = original !== "" && !original.startsWith("[交互选择]") ? original : "";
  if (chosen !== "") return summary === "" ? chosen : `${chosen}\n[交互选择] ${summary}`;
  return summary === "" ? "[交互选择]" : `[交互选择] ${summary}`;
}

function turnStatsView(stats) {
  if (stats === null || typeof stats !== "object") return null;
  const usage = stats.usage !== null && typeof stats.usage === "object" ? stats.usage : {};
  const subagentUsage =
    stats.subagent_usage !== null && typeof stats.subagent_usage === "object"
      ? stats.subagent_usage
      : {};
  const durationMs = Math.max(0, Number(stats.duration_ms) || 0);
  const hit = Math.max(0, Number(usage.cache_hit_tokens) || 0);
  const total = Math.max(0, (Number(usage.total_tokens) || 0) - hit);
  const input = Math.max(0, (Number(usage.input_tokens) || 0) - hit);
  const output = Math.max(0, Number(usage.output_tokens) || 0);
  const subagentHit = Math.max(0, Number(subagentUsage.cache_hit_tokens) || 0);
  const subagent = Math.max(0, (Number(subagentUsage.total_tokens) || 0) - subagentHit);
  if (!(durationMs > 0) && !(total > 0)) return null;
  return { durationMs, total, hit, input, output, subagent };
}

const PROCESS_CATEGORY_BY_TOOL = {
  host_tools_call: "工具",
  search: "搜索代码",
  glob: "搜索代码",
  grep: "搜索代码",
  web_search: "搜索网页",
  web_fetch: "访问网页",
  read_file: "读取文件",
  list_directory: "查看目录",
  exec: "执行命令",
  write_file: "修改文件",
  edit_file: "修改文件",
  skill: "加载上下文",
  Skill: "加载上下文",
};

const PROCESS_LABEL_BY_TOOL = {
  host_tools_call: "调用工具",
  search: "搜索",
  glob: "搜索文件",
  grep: "搜索代码",
  web_search: "搜索网页",
  web_fetch: "访问网页",
  read_file: "读取文件",
  list_directory: "查看目录",
  exec: "执行命令",
  write_file: "写入文件",
  edit_file: "修改文件",
  skill: "加载技能",
  Skill: "加载技能",
};

function processStepLabel(name, args) {
  const base = PROCESS_LABEL_BY_TOOL[name] ?? name ?? "工具调用";
  if (name === "host_tools_call") {
    const inner = String(args.name ?? "");
    return inner === "" ? base : `${base} · host_tools_call · ${inner}`;
  }
  if (name === "search" || name === "grep" || name === "glob") {
    const query = String(args.query ?? args.pattern ?? "");
    return query === "" ? base : `${base} · ${query}`;
  }
  const target = String(args.path ?? args.file_path ?? args.command ?? "");
  return target === "" ? base : `${base} · ${target}`;
}

export function processView(reasoning, toolCalls, contexts = []) {
  const steps = [];
  const categories = new Map();
  for (const content of contexts) {
    const skill = String(content).match(/<skill_?content\s+name="([^"]+)"/i);
    const category = skill ? "加载技能" : "上下文注入";
    categories.set(category, (categories.get(category) ?? 0) + 1);
    steps.push({
      label: skill ? `加载技能 · ${skill[1]}` : "上下文注入",
      arguments: "",
      output: String(content),
    });
  }
  for (const call of toolCalls) {
    let args = {};
    try {
      const parsed = JSON.parse(call.arguments);
      if (parsed !== null && typeof parsed === "object" && !Array.isArray(parsed)) args = parsed;
    } catch {
      // 工具参数不是合法 JSON 时仍保留步骤标签。
    }
    const name = call.name ?? "";
    const category = PROCESS_CATEGORY_BY_TOOL[name] ?? name;
    categories.set(category, (categories.get(category) ?? 0) + 1);
    steps.push({
      label: processStepLabel(name, args),
      arguments: call.arguments,
      output: call.output ?? "",
    });
  }
  if (reasoning.trim() === "" && steps.length === 0) return undefined;
  const summary =
    [...categories.entries()]
      .sort((left, right) => right[1] - left[1])
      .slice(0, 3)
      .map(([name]) => name)
      .join("、") || "思考";
  return {
    title: "思考过程",
    summary,
    ...(reasoning.trim() === "" ? {} : { reasoning }),
    ...(steps.length === 0 ? {} : { steps }),
  };
}

export function toTranscriptMessages(
  messages,
  offset = 0,
  userTurnsBefore = 0,
  userAttachments = [],
  userPrompts = [],
  turnStats = [],
) {
  if (!Array.isArray(messages)) return [];
  const base = Number.isFinite(offset) ? Number(offset) : 0;
  let turn = Number.isFinite(Number(userTurnsBefore)) ? Number(userTurnsBefore) : 0;
  const toolOutputs = new Map();
  for (const item of messages) {
    if (item === null || typeof item !== "object" || textOf(item.role) !== "tool") continue;
    const id = textOf(item.tool_call_id);
    if (id === "") continue;
    const output = toolResultText(item.content);
    const previous = toolOutputs.get(id);
    toolOutputs.set(id, previous === undefined ? output : `${previous}\n${output}`);
  }
  const out = [];
  const pending = { reasoning: [], toolCalls: [], contexts: [], producedFiles: [], sourceIndex: 0 };

  function hasPending() {
    return (
      pending.reasoning.length > 0 ||
      pending.toolCalls.length > 0 ||
      pending.contexts.length > 0 ||
      pending.producedFiles.length > 0
    );
  }

  function mergeProducedFiles(...lists) {
    const result = [];
    const seen = new Set();
    for (const list of lists) {
      for (const file of list ?? []) {
        const key = String(file?.path ?? file?.name ?? "");
        if (key === "" || seen.has(key)) continue;
        seen.add(key);
        result.push(file);
      }
    }
    return result;
  }

  function takePending() {
    const value = {
      reasoning: pending.reasoning.filter((text) => text.trim() !== "").join("\n\n"),
      toolCalls: pending.toolCalls.slice(),
      contexts: pending.contexts.slice(),
      producedFiles: pending.producedFiles.slice(),
      sourceIndex: pending.sourceIndex,
    };
    pending.reasoning = [];
    pending.toolCalls = [];
    pending.contexts = [];
    pending.producedFiles = [];
    return value;
  }

  function pushProcessOnly() {
    if (!hasPending()) return;
    const value = takePending();
    const process = processView(value.reasoning, value.toolCalls, value.contexts);
    out.push({
      id: `process-${value.sourceIndex}`,
      role: "assistant",
      content: "",
      sourceIndex: value.sourceIndex,
      ...(turn > 0 ? { turn } : {}),
      ...(process === undefined ? {} : { process }),
      ...(value.producedFiles.length === 0 ? {} : { producedFiles: value.producedFiles }),
    });
  }

  for (let index = 0; index < messages.length; index += 1) {
    const message = messages[index];
    const record = message !== null && typeof message === "object" ? message : {};
    const role = textOf(record.role) || "assistant";
    // 工具结果与上下文注入不进入对话正文；它们在“思考过程”里折叠保留。
    if (role === "tool") continue;
    if (role === "system") {
      const content = textOf(record.content);
      if (content.trim() !== "") {
        pending.contexts.push(content);
        pending.sourceIndex = base + index;
      }
      continue;
    }
    const id = `${textOf(record.id) || `message-${base + index}`}`;
    const parts = messageParts(record, toolOutputs);
    if (role === "user") {
      const carriedContexts = pending.contexts;
      const contextIndex = pending.sourceIndex;
      pending.contexts = [];
      pushProcessOnly();
      if (carriedContexts.length > 0) {
        pending.contexts = carriedContexts;
        pending.sourceIndex = contextIndex;
      }
      turn += 1;
      const attachments = transcriptAttachments(
        Array.isArray(userAttachments) ? userAttachments[turn - 1] : undefined,
      );
      out.push({
        id,
        role,
        content: userDisplayContent(record, parts.content, turn, userPrompts, messages, base),
        sourceIndex: base + index,
        ...(turn > 0 ? { turn } : {}),
        ...(attachments.length > 0 ? { attachments } : {}),
      });
      continue;
    }
    if (role === "assistant") {
      const hasProcess =
        parts.reasoning.trim() !== "" ||
        parts.toolCalls.length > 0 ||
        parts.producedFiles.length > 0;
      if (parts.content.trim() === "") {
        if (hasProcess) {
          if (parts.reasoning.trim() !== "") pending.reasoning.push(parts.reasoning);
          pending.toolCalls.push(...parts.toolCalls);
          pending.producedFiles = mergeProducedFiles(pending.producedFiles, parts.producedFiles);
          pending.sourceIndex = base + index;
        }
        continue;
      }
      const value = takePending();
      const reasoning = [value.reasoning, parts.reasoning]
        .filter((text) => text.trim() !== "")
        .join("\n\n");
      const toolCalls = [...value.toolCalls, ...parts.toolCalls];
      const producedFiles = mergeProducedFiles(value.producedFiles, parts.producedFiles);
      const process = processView(reasoning, toolCalls, value.contexts);
      out.push({
        id,
        role,
        content: parts.content,
        sourceIndex: base + index,
        ...(turn > 0 ? { turn } : {}),
        ...(process === undefined ? {} : { process }),
        ...(producedFiles.length === 0 ? {} : { producedFiles }),
      });
      continue;
    }
    out.push({
      id,
      role,
      content: parts.content,
      sourceIndex: base + index,
      ...(turn > 0 ? { turn } : {}),
      ...(parts.reasoning === "" ? {} : { reasoning: parts.reasoning }),
      ...(parts.toolCalls.length === 0 ? {} : { toolCalls: parts.toolCalls }),
      ...(parts.producedFiles.length === 0 ? {} : { producedFiles: parts.producedFiles }),
    });
  }
  pushProcessOnly();
  const statsByTurn = new Map();
  for (const item of Array.isArray(turnStats) ? turnStats : []) {
    if (item === null || typeof item !== "object") continue;
    const turnNumber = Number(item.turn);
    if (Number.isFinite(turnNumber)) statsByTurn.set(turnNumber, item);
  }
  const lastIndexByTurn = new Map();
  out.forEach((item, index) => {
    const turnNumber = Number(item.turn);
    if (Number.isFinite(turnNumber)) lastIndexByTurn.set(turnNumber, index);
  });
  const withStats = [];
  for (let index = 0; index < out.length; index += 1) {
    let item = out[index];
    const turnNumber = Number(item.turn);
    if (Number.isFinite(turnNumber) && lastIndexByTurn.get(turnNumber) === index) {
      const stats = statsByTurn.get(turnNumber);
      if (stats !== undefined) {
        const view = turnStatsView(stats);
        if (view !== null) item = { ...item, stats: view };
      }
    }
    withStats.push(item);
  }
  return withStats;
}

export function normalizeAttachments(value) {
  if (!Array.isArray(value)) return [];
  return value.flatMap((item) => {
    if (item === null || typeof item !== "object") return [];
    const name = textOf(item.name);
    if (name === "") return [];
    return [
      {
        id: textOf(item.id) || name,
        name,
        size: Number.isFinite(Number(item.size)) ? Number(item.size) : 0,
        type: textOf(item.type || item.mime),
        status: "uploading",
      },
    ];
  });
}

export function parseLocalCommand(text) {
  const match = /^\/([A-Za-z]+)(?:\s+([\s\S]*))?$/.exec(String(text ?? "").trim());
  if (match === null) return null;
  const name = match[1];
  if (!["new", "retry", "rewind", "export", "model", "help", "compact"].includes(name)) return null;
  return { name, arg: (match[2] ?? "").trim() };
}

