export interface TranscriptToolCallView {
  readonly name: string;
  readonly arguments: string;
}

export interface TranscriptFileView {
  readonly name: string;
  readonly path: string;
}

export interface TranscriptAttachmentView {
  readonly name: string;
  readonly path: string;
  readonly mime: string;
  readonly kind: string;
  readonly size: number;
}

export interface TranscriptMessageView {
  readonly id: string;
  readonly role: string;
  readonly content: string;
  readonly status: "complete" | "streaming" | "error";
  readonly turn?: number;
  readonly sourceIndex?: number;
  readonly reasoning?: string;
  readonly toolCalls?: readonly TranscriptToolCallView[];
  readonly producedFiles?: readonly TranscriptFileView[];
  readonly attachments?: readonly TranscriptAttachmentView[];
}

export interface TranscriptMessageInput {
  readonly id?: unknown;
  readonly role?: unknown;
  readonly content?: unknown;
  readonly text?: unknown;
  readonly status?: unknown;
  readonly turn?: unknown;
  readonly sourceIndex?: unknown;
  readonly reasoning?: unknown;
  readonly toolCalls?: unknown;
  readonly tool_calls?: unknown;
  readonly producedFiles?: unknown;
  readonly attachments?: unknown;
}

export interface LocalStreamState {
  readonly content: string;
  readonly done: boolean;
}

function text(value: unknown): string {
  return typeof value === "string" ? value : value === undefined || value === null ? "" : String(value);
}

export function normalizeTranscriptMessages(
  input: unknown,
  localStreams: Readonly<Record<string, LocalStreamState>> = {},
): TranscriptMessageView[] {
  if (!Array.isArray(input)) return [];
  return input.map((raw, index) => {
    const message = typeof raw === "object" && raw !== null ? (raw as TranscriptMessageInput) : {};
    const id = text(message.id) || `message-${index}`;
    const stream = localStreams[id];
    const propContent = text(message.content ?? message.text);
    const content =
      stream !== undefined && (!stream.done || propContent === "") ? stream.content : propContent;
    const status = stream !== undefined
      ? stream.done ? "complete" : "streaming"
      : message.status === "streaming" || message.status === "error"
        ? message.status
        : "complete";
    const turnValue = Number(message.turn);
    const sourceIndexValue = Number(message.sourceIndex);
    let reasoning = "";
    if (Array.isArray(message.reasoning)) {
      reasoning = message.reasoning.map((item) => text(item)).join("\n").trim();
    } else if (typeof message.reasoning === "string") {
      reasoning = message.reasoning.trim();
    }
    const rawToolCalls = Array.isArray(message.toolCalls)
      ? message.toolCalls
      : Array.isArray(message.tool_calls)
        ? message.tool_calls
        : [];
    const toolCalls = rawToolCalls.flatMap((raw) => {
      if (raw === null || typeof raw !== "object") return [];
      const item = raw as Record<string, unknown>;
      const name = text(item.name);
      if (name === "") return [];
      const args = item.arguments;
      return [
        {
          name,
          arguments: typeof args === "string" ? args : args === undefined || args === null ? "" : JSON.stringify(args),
        },
      ];
    });
    const producedFiles = Array.isArray(message.producedFiles)
      ? message.producedFiles.flatMap((raw) => {
          if (raw === null || typeof raw !== "object") return [];
          const item = raw as Record<string, unknown>;
          const path = text(item.path);
          if (path === "") return [];
          return [{ name: text(item.name) || path, path }];
        })
      : [];
    const attachments = Array.isArray(message.attachments)
      ? message.attachments.flatMap((raw) => {
          if (raw === null || typeof raw !== "object") return [];
          const item = raw as Record<string, unknown>;
          const name = text(item.name);
          if (name === "") return [];
          return [
            {
              name,
              path: text(item.path),
              mime: text(item.mime),
              kind: text(item.kind),
              size: Number.isFinite(Number(item.size)) ? Number(item.size) : 0,
            },
          ];
        })
      : [];
    return {
      id,
      role: text(message.role),
      content,
      status,
      ...(Number.isFinite(turnValue) && turnValue >= 1 ? { turn: Math.floor(turnValue) } : {}),
      ...(Number.isInteger(sourceIndexValue) && sourceIndexValue >= 0
        ? { sourceIndex: sourceIndexValue }
        : {}),
      ...(reasoning === "" ? {} : { reasoning }),
      ...(toolCalls.length === 0 ? {} : { toolCalls }),
      ...(producedFiles.length === 0 ? {} : { producedFiles }),
      ...(attachments.length > 0 ? { attachments } : {}),
    };
  });
}
