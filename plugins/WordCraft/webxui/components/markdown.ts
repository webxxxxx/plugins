/**
 * 安全 Markdown 解析：只产出结构化 AST，渲染层用 Svelte 文本节点/组件输出，
 * 不使用 `{@html}`；未闭合 fence、恶意 HTML、坏链接只会降级成文本。
 */
import { safeHref } from "./href";

export interface MarkdownSpan {
  readonly kind: "text" | "code" | "link" | "break" | "math";
  readonly text: string;
  readonly bold?: boolean;
  readonly italic?: boolean;
  readonly href?: string;
  readonly display?: boolean;
}

export interface MarkdownCodeBlock {
  readonly type: "code";
  readonly language: string;
  readonly code: string;
  readonly closed: boolean;
}

export type MarkdownBlock =
  | { readonly type: "math"; readonly code: string; readonly display: boolean }
  | { readonly type: "paragraph"; readonly spans: readonly MarkdownSpan[] }
  | { readonly type: "heading"; readonly level: number; readonly spans: readonly MarkdownSpan[] }
  | { readonly type: "list"; readonly ordered: boolean; readonly items: readonly (readonly MarkdownSpan[])[] }
  | {
      readonly type: "table";
      readonly header: readonly (readonly MarkdownSpan[])[];
      readonly rows: readonly (readonly (readonly MarkdownSpan[])[])[];
    }
  | { readonly type: "quote"; readonly spans: readonly MarkdownSpan[] }
  | { readonly type: "hr" }
  | MarkdownCodeBlock;

const FENCE_OPEN = /^```([A-Za-z0-9_+-]*)\s*$/;
const FENCE_CLOSE = /^```\s*$/;
const HEADING = /^(#{1,6})\s+(.*)$/;
const UL_ITEM = /^\s*[-*+]\s+(.*)$/;
const OL_ITEM = /^\s*\d+[.)]\s+(.*)$/;
const QUOTE = /^\s*>\s?(.*)$/;
const HR = /^\s*(?:-{3,}|\*{3,}|_{3,})\s*$/;

export function parseInline(source: string): MarkdownSpan[] {
  const spans: MarkdownSpan[] = [];
  let buffer = "";
  const flush = (): void => {
    if (buffer !== "") spans.push({ kind: "text", text: buffer });
    buffer = "";
  };
  let index = 0;
  while (index < source.length) {
    const char = source.charAt(index);
    if (char === "\\" && (source[index + 1] === "(" || source[index + 1] === "[")) {
      const close = source[index + 1] === "(" ? "\\)" : "\\]";
      const end = source.indexOf(close, index + 2);
      if (end > index + 2) {
        flush();
        spans.push({
          kind: "math",
          text: source.slice(index, end + 2),
          ...(source[index + 1] === "[" ? { display: true } : {}),
        });
        index = end + 2;
        continue;
      }
    }
    if (char === "$") {
      if (source[index + 1] === "$") {
        const end = source.indexOf("$$", index + 2);
        if (end > index + 2) {
          flush();
          spans.push({
            kind: "math",
            text: source.slice(index, end + 2),
            display: true,
          });
          index = end + 2;
          continue;
        }
      } else {
        const end = source.indexOf("$", index + 1);
        if (end > index + 1) {
          const body = source.slice(index + 1, end);
          if (body.trim() !== "" && !body.includes("\n") && !/^\d/.test(body)) {
            flush();
            spans.push({ kind: "math", text: source.slice(index, end + 1) });
            index = end + 1;
            continue;
          }
        }
      }
    }
    if (char === "`") {
      const end = source.indexOf("`", index + 1);
      if (end > index + 1) {
        flush();
        spans.push({ kind: "code", text: source.slice(index + 1, end) });
        index = end + 1;
        continue;
      }
    }
    if (char === "*" || char === "_") {
      const double = source.startsWith(char + char, index);
      const marker = double ? char + char : char;
      const end = source.indexOf(marker, index + marker.length);
      if (end > index + marker.length) {
        const text = source.slice(index + marker.length, end);
        if (text.trim() !== "") {
          flush();
          spans.push({
            kind: "text",
            text,
            ...(double ? { bold: true } : { italic: true }),
          });
          index = end + marker.length;
          continue;
        }
      }
    }
    if (char === "[" && source[index + 1] !== undefined) {
      const close = source.indexOf("](", index + 1);
      if (close > index + 1) {
        const end = source.indexOf(")", close + 2);
        if (end > close + 2) {
          const label = source.slice(index + 1, close);
          const href = safeHref(source.slice(close + 2, end));
          flush();
          spans.push(
            href === undefined
              ? { kind: "text", text: `[${label}](${source.slice(close + 2, end)})` }
              : { kind: "link", text: label, href },
          );
          index = end + 1;
          continue;
        }
      }
    }
    if (char === "\n") {
      flush();
      spans.push({ kind: "break", text: "\n" });
      index += 1;
      continue;
    }
    buffer += char;
    index += 1;
  }
  flush();
  return spans;
}

/** 解析 Markdown ；输入可以是不完整/正在流式生成的文本。 */
export function parseMarkdown(source: string): MarkdownBlock[] {
  const blocks: MarkdownBlock[] = [];
  const lines = source.replaceAll("\r\n", "\n").replaceAll("\r", "\n").split("\n");
  let index = 0;
  let paragraph: string[] = [];
  const flushParagraph = (): void => {
    if (paragraph.length === 0) return;
    blocks.push({ type: "paragraph", spans: parseInline(paragraph.join("\n")) });
    paragraph = [];
  };
  while (index < lines.length) {
    const line = lines[index] ?? "";
    const fence = FENCE_OPEN.exec(line);
    if (fence !== null) {
      flushParagraph();
      const code: string[] = [];
      let closed = false;
      index += 1;
      while (index < lines.length) {
        const current = lines[index] ?? "";
        if (FENCE_CLOSE.test(current)) {
          closed = true;
          index += 1;
          break;
        }
        code.push(current);
        index += 1;
      }
      blocks.push({
        type: "code",
        language: fence[1] ?? "",
        code: code.join("\n"),
        closed,
      });
      continue;
    }
    const trimmedLine = line.trim();
    if (trimmedLine.startsWith("$$") || trimmedLine.startsWith("\\[")) {
      const open = trimmedLine.startsWith("$$") ? "$$" : "\\[";
      const close = open === "$$" ? "$$" : "\\]";
      const after = trimmedLine.slice(open.length);
      const closeAt = after.indexOf(close);
      let raw: string | undefined;
      let cursor = index + 1;
      if (closeAt >= 0) {
        raw = open + after.slice(0, closeAt + close.length);
      } else {
        const body = [after];
        let found = false;
        while (cursor < lines.length) {
          const candidate = lines[cursor] ?? "";
          const position = candidate.indexOf(close);
          if (position >= 0) {
            body.push(candidate.slice(0, position + close.length));
            found = true;
            cursor += 1;
            break;
          }
          body.push(candidate);
          cursor += 1;
        }
        if (found) raw = open + body.join("\n");
      }
      if (raw !== undefined) {
        flushParagraph();
        blocks.push({ type: "math", code: raw, display: true });
        index = cursor;
        continue;
      }
    }
    if (line.trim() === "") {
      flushParagraph();
      index += 1;
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading !== null) {
      flushParagraph();
      blocks.push({
        type: "heading",
        level: heading[1]?.length ?? 1,
        spans: parseInline(heading[2] ?? ""),
      });
      index += 1;
      continue;
    }
    if (line.includes("|") && isTableSeparator(lines[index + 1] ?? "")) {
      flushParagraph();
      const header = tableCells(line).map(parseInline);
      index += 2;
      const rows: MarkdownSpan[][][] = [];
      while (
        index < lines.length &&
        (lines[index] ?? "").includes("|") &&
        (lines[index] ?? "").trim() !== ""
      ) {
        rows.push(tableCells(lines[index] ?? "").map(parseInline));
        index += 1;
      }
      blocks.push({ type: "table", header, rows });
      continue;
    }
    if (HR.test(line)) {
      flushParagraph();
      blocks.push({ type: "hr" });
      index += 1;
      continue;
    }
    const quote = QUOTE.exec(line);
    if (quote !== null) {
      flushParagraph();
      const parts: string[] = [];
      while (index < lines.length) {
        const match = QUOTE.exec(lines[index] ?? "");
        if (match === null) break;
        parts.push(match[1] ?? "");
        index += 1;
      }
      blocks.push({ type: "quote", spans: parseInline(parts.join("\n")) });
      continue;
    }
    const ordered = OL_ITEM.exec(line) !== null;
    if (ordered || UL_ITEM.test(line)) {
      flushParagraph();
      const items: string[][] = [];
      while (index < lines.length) {
        const current = lines[index] ?? "";
        const match = ordered ? OL_ITEM.exec(current) : UL_ITEM.exec(current);
        if (match === null) break;
        items.push([match[1] ?? ""]);
        index += 1;
        while (index < lines.length && /^\s{2,}\S/.test(lines[index] ?? "")) {
          items[items.length - 1]?.push((lines[index] ?? "").trim());
          index += 1;
        }
      }
      blocks.push({
        type: "list",
        ordered,
        items: items.map((parts) => parseInline(parts.join("\n"))),
      });
      continue;
    }
    paragraph.push(line);
    index += 1;
  }
  flushParagraph();
  return blocks;
}

function isTableSeparator(line: string): boolean {
  if (!line.includes("|")) return false;
  const cells = tableCells(line);
  return cells.length > 0 && cells.every((cell) => /^:?-{3,}:?$/.test(cell));
}

function tableCells(line: string): string[] {
  let text = line.trim();
  if (text.startsWith("|")) text = text.slice(1);
  if (text.endsWith("|")) text = text.slice(0, -1);
  return text.split("|").map((cell) => cell.trim());
}

/** 流式 Markdown：按空行（fence 外）切分稳定块，已提交块只解析一次，尾部单独重解析。 */
export class MarkdownStreamParser {
  private source = "";
  private pending = "";
  private committed: MarkdownBlock[] = [];
  private tail: MarkdownBlock[] = [];
  private scanOffset = 0;
  private inFence = false;
  private mathClose = "";

  private updateMathState(line: string): void {
    const trimmed = line.trim();
    if (this.mathClose !== "") {
      if (line.includes(this.mathClose)) this.mathClose = "";
      return;
    }
    if (trimmed.startsWith("$$")) {
      if (!trimmed.slice(2).includes("$$")) this.mathClose = "$$";
    } else if (trimmed.startsWith("\\[")) {
      if (!trimmed.slice(2).includes("\\]")) this.mathClose = "\\]";
    }
  }

  push(chunk: string): readonly MarkdownBlock[] {
    this.source += chunk;
    this.pending += chunk;
    let cursor = this.scanOffset;
    while (true) {
      const newline = this.pending.indexOf("\n", cursor);
      if (newline < 0) break;
      const line = this.pending.slice(cursor, newline);
      cursor = newline + 1;
      if (FENCE_OPEN.test(line) || FENCE_CLOSE.test(line)) {
        this.inFence = !this.inFence;
      } else if (!this.inFence) {
        this.updateMathState(line);
      }
      if (!this.inFence && this.mathClose === "" && line.trim() === "") {
        this.committed.push(...parseMarkdown(this.pending.slice(0, cursor)));
        this.pending = this.pending.slice(cursor);
        cursor = 0;
      }
    }
    this.scanOffset = cursor;
    this.tail = parseMarkdown(this.pending);
    return [...this.committed, ...this.tail];
  }

  /** 提交当前全部 block 为稳定前缀；后续 push 从前缀之后继续。 */
  commit(): readonly MarkdownBlock[] {
    if (this.pending !== "") {
      this.committed.push(...parseMarkdown(this.pending));
      this.pending = "";
    }
    this.scanOffset = 0;
    this.inFence = false;
    this.mathClose = "";
    this.tail = [];
    return [...this.committed];
  }

  current(): readonly MarkdownBlock[] {
    return [...this.committed, ...this.tail];
  }

  sourceText(): string {
    return this.source;
  }
}
