export interface TranscriptMessageView {
  readonly id: string;
  readonly role: string;
  readonly content: string;
  readonly status: "complete" | "streaming" | "error";
  readonly turn?: number;
}

export interface TranscriptMessageInput {
  readonly id?: unknown;
  readonly role?: unknown;
  readonly content?: unknown;
  readonly text?: unknown;
  readonly status?: unknown;
  readonly turn?: unknown;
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
    return {
      id,
      role: text(message.role),
      content,
      status,
      ...(Number.isFinite(turnValue) && turnValue >= 1 ? { turn: Math.floor(turnValue) } : {}),
    };
  });
}
