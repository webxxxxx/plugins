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

function messageParts(message) {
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
        return [
          {
            name,
            arguments:
              typeof call.arguments === "string"
                ? call.arguments
                : JSON.stringify(call.arguments ?? {}),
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

export function toTranscriptMessages(
  messages,
  offset = 0,
  userTurnsBefore = 0,
  userAttachments = [],
  userPrompts = [],
) {
  if (!Array.isArray(messages)) return [];
  const base = Number.isFinite(offset) ? Number(offset) : 0;
  let turn = Number.isFinite(Number(userTurnsBefore)) ? Number(userTurnsBefore) : 0;
  const suggestionToolIds = new Set();
  for (const message of messages) {
    if (message === null || typeof message !== "object" || message.role !== "assistant") continue;
    if (!Array.isArray(message.tool_calls)) continue;
    for (const call of message.tool_calls) {
      if (call?.name === "suggest_next_steps" && call.id !== undefined) {
        suggestionToolIds.add(textOf(call.id));
      }
    }
  }
  return messages.map((message, index) => {
    const record = message !== null && typeof message === "object" ? message : {};
    const role = textOf(record.role) || "assistant";
    if (role === "tool" && suggestionToolIds.has(textOf(record.tool_call_id))) return null;
    const id = `${textOf(record.id) || `message-${base + index}`}`;
    let attachments = [];
    if (role === "user") {
      turn += 1;
      attachments = transcriptAttachments(
        Array.isArray(userAttachments) ? userAttachments[turn - 1] : undefined,
      );
    }
    const parts = messageParts(record);
    if (
      role === "assistant" &&
      parts.content.trim() === "" &&
      parts.reasoning.trim() === "" &&
      parts.toolCalls.length === 0 &&
      parts.producedFiles.length === 0
    ) {
      return null;
    }
    return {
      id,
      role,
      content:
        role === "user"
          ? userDisplayContent(record, parts.content, turn, userPrompts, messages, base)
          : parts.content,
      sourceIndex: base + index,
      ...(turn > 0 ? { turn } : {}),
      ...(parts.reasoning === "" ? {} : { reasoning: parts.reasoning }),
      ...(parts.toolCalls.length === 0 ? {} : { toolCalls: parts.toolCalls }),
      ...(parts.producedFiles.length === 0 ? {} : { producedFiles: parts.producedFiles }),
      ...(attachments.length > 0 ? { attachments } : {}),
    };
  }).filter((item) => item !== null);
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
  if (!["new", "retry", "rewind", "export", "model", "help"].includes(name)) return null;
  return { name, arg: (match[2] ?? "").trim() };
}

