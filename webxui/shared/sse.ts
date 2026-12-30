/**
 * 通用 SSE 增量解析：任意切分、多行 data、注释行与 id/event 字段。
 * 网络读取与事件语义（run 事件、capability 流等）由调用方负责。
 */

export interface SseMessage {
  readonly event: string;
  readonly data: string;
  readonly id?: string;
}

export interface SseParser {
  push(chunk: string): void;
  end(): void;
}

interface SseState {
  buffer: string;
  eventName: string;
  dataLines: string[];
  messageId: string | undefined;
}

function dispatchSse(state: SseState, onMessage: (message: SseMessage) => void): void {
  if (state.dataLines.length > 0) {
    onMessage({
      event: state.eventName === "" ? "message" : state.eventName,
      data: state.dataLines.join("\n"),
      ...(state.messageId === undefined ? {} : { id: state.messageId }),
    });
  }
  state.eventName = "";
  state.dataLines = [];
  state.messageId = undefined;
}

function processSseLine(
  state: SseState,
  line: string,
  onMessage: (message: SseMessage) => void,
): void {
  const clean = line.endsWith("\r") ? line.slice(0, -1) : line;
  if (clean === "") {
    dispatchSse(state, onMessage);
    return;
  }
  if (clean.startsWith(":")) return;
  const colon = clean.indexOf(":");
  const field = colon === -1 ? clean : clean.slice(0, colon);
  let value = colon === -1 ? "" : clean.slice(colon + 1);
  if (value.startsWith(" ")) value = value.slice(1);
  if (field === "event") state.eventName = value;
  else if (field === "data") state.dataLines.push(value);
  else if (field === "id" && !value.includes("\u0000")) state.messageId = value;
}

/** 增量 SSE 解析：支持任意切分、多行 data、注释行与 id/event 字段。 */
export function createSseParser(onMessage: (message: SseMessage) => void): SseParser {
  const state: SseState = { buffer: "", eventName: "", dataLines: [], messageId: undefined };
  return {
    push(chunk) {
      state.buffer += chunk;
      let index = state.buffer.indexOf("\n");
      while (index >= 0) {
        processSseLine(state, state.buffer.slice(0, index), onMessage);
        state.buffer = state.buffer.slice(index + 1);
        index = state.buffer.indexOf("\n");
      }
    },
    end() {
      if (state.buffer !== "") {
        processSseLine(state, state.buffer, onMessage);
        state.buffer = "";
      }
      dispatchSse(state, onMessage);
    },
  };
}
