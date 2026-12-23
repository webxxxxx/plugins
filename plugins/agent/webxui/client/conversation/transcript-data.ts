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
  readonly attachments?: readonly TranscriptAttachmentView[];
}

export interface TranscriptMessageInput {
  readonly id?: unknown;
  readonly role?: unknown;
  readonly content?: unknown;
  readonly text?: unknown;
  readonly status?: unknown;
  readonly turn?: unknown;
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
      ...(attachments.length > 0 ? { attachments } : {}),
    };
  });
}
