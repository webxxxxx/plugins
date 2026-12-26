// deck 文档的轻量 Markdown 渲染：只生成 DOM，不拼接 HTML，避免注入。
// 支持标题、段落、列表、引用、围栏代码、粗体/斜体/行内代码/链接。

function isSpecial(line) {
  return (
    /^(#{1,6})\s+/.test(line) ||
    /^\s*```/.test(line) ||
    /^\s*>\s?/.test(line) ||
    /^\s*(?:[-*+]|\d+[.)])\s+/.test(line) ||
    /^\s*(?:---|\*\*\*|___)\s*$/.test(line)
  );
}

/** 纯解析：返回块级 AST，供单测与 DOM 渲染复用。 */
export function parseMarkdownBlocks(markdown) {
  const lines = String(markdown ?? "").replace(/\r\n?/g, "\n").split("\n");
  const blocks = [];
  let index = 0;
  const pushParagraph = (paragraph) => {
    if (paragraph.length > 0) blocks.push({ type: "paragraph", lines: paragraph.slice() });
  };
  while (index < lines.length) {
    const line = lines[index];
    if (!line.trim()) {
      index += 1;
      continue;
    }
    const fence = line.match(/^\s*```\s*([^\s`]*)\s*$/);
    if (fence) {
      const language = fence[1] || "";
      const code = [];
      index += 1;
      while (index < lines.length && !/^\s*```\s*$/.test(lines[index])) {
        code.push(lines[index]);
        index += 1;
      }
      if (index < lines.length) index += 1;
      blocks.push({ type: "code", language, text: code.join("\n") });
      continue;
    }
    const heading = line.match(/^(#{1,6})\s+(.*)$/);
    if (heading) {
      blocks.push({ type: "heading", level: heading[1].length, text: heading[2].trim() });
      index += 1;
      continue;
    }
    if (/^\s*(?:---|\*\*\*|___)\s*$/.test(line)) {
      blocks.push({ type: "hr" });
      index += 1;
      continue;
    }
    if (/^\s*>\s?/.test(line)) {
      const quote = [];
      while (index < lines.length && /^\s*>\s?/.test(lines[index])) {
        quote.push(lines[index].replace(/^\s*>\s?/, ""));
        index += 1;
      }
      blocks.push({ type: "quote", lines: quote });
      continue;
    }
    const listItem = line.match(/^\s*(?:([-*+])|(\d+)[.)])\s+(.*)$/);
    if (listItem) {
      const ordered = Boolean(listItem[2]);
      const items = [];
      while (index < lines.length) {
        const item = lines[index].match(/^\s*(?:(?:[-*+])|(?:\d+[.)]))\s+(.*)$/);
        if (!item) break;
        items.push(item[1]);
        index += 1;
      }
      blocks.push({ type: "list", ordered, items });
      continue;
    }
    const paragraph = [];
    while (index < lines.length && lines[index].trim() && !isSpecial(lines[index])) {
      paragraph.push(lines[index]);
      index += 1;
    }
    if (paragraph.length === 0) {
      paragraph.push(lines[index]);
      index += 1;
    }
    pushParagraph(paragraph);
  }
  return blocks;
}

/** 行内 token；链接只允许 http(s)/mailto/站内相对地址。 */
export function parseInlineTokens(text) {
  const value = String(text ?? "");
  const tokens = [];
  const pattern = /\*\*([^*]+)\*\*|`([^`]+)`|\*([^*]+)\*|\[([^\]]+)\]\(([^)]+)\)/g;
  let last = 0;
  for (const match of value.matchAll(pattern)) {
    if (match.index > last) tokens.push({ type: "text", text: value.slice(last, match.index) });
    if (match[1] !== undefined) tokens.push({ type: "strong", text: match[1] });
    else if (match[2] !== undefined) tokens.push({ type: "code", text: match[2] });
    else if (match[3] !== undefined) tokens.push({ type: "em", text: match[3] });
    else if (match[4] !== undefined) tokens.push({ type: "link", text: match[4], url: match[5] });
    last = match.index + match[0].length;
  }
  if (last < value.length) tokens.push({ type: "text", text: value.slice(last) });
  return tokens;
}

function safeUrl(url) {
  const value = String(url ?? "").trim();
  if (/^(https?:|mailto:)/i.test(value) || /^[/.#]/.test(value)) return value;
  return null;
}

function appendInline(parent, text) {
  for (const token of parseInlineTokens(text)) {
    if (token.type === "text") {
      parent.append(document.createTextNode(token.text));
    } else if (token.type === "strong") {
      const node = document.createElement("strong");
      node.textContent = token.text;
      parent.append(node);
    } else if (token.type === "em") {
      const node = document.createElement("em");
      node.textContent = token.text;
      parent.append(node);
    } else if (token.type === "code") {
      const node = document.createElement("code");
      node.textContent = token.text;
      parent.append(node);
    } else if (token.type === "link") {
      const url = safeUrl(token.url);
      if (!url) {
        parent.append(document.createTextNode(token.text));
        continue;
      }
      const link = document.createElement("a");
      link.href = url;
      link.textContent = token.text;
      if (/^https?:/i.test(url)) {
        link.target = "_blank";
        link.rel = "noopener noreferrer";
      }
      parent.append(link);
    }
  }
}

function appendLines(parent, lines) {
  lines.forEach((line, index) => {
    if (index > 0) parent.append(document.createElement("br"));
    appendInline(parent, line);
  });
}

export function renderMarkdown(container, markdown) {
  container.replaceChildren();
  for (const block of parseMarkdownBlocks(markdown)) {
    if (block.type === "heading") {
      const node = document.createElement(`h${Math.min(6, Math.max(1, block.level))}`);
      appendInline(node, block.text);
      container.append(node);
    } else if (block.type === "paragraph") {
      const node = document.createElement("p");
      appendLines(node, block.lines);
      container.append(node);
    } else if (block.type === "list") {
      const node = document.createElement(block.ordered ? "ol" : "ul");
      for (const item of block.items) {
        const row = document.createElement("li");
        appendInline(row, item);
        node.append(row);
      }
      container.append(node);
    } else if (block.type === "quote") {
      const node = document.createElement("blockquote");
      const paragraph = document.createElement("p");
      appendLines(paragraph, block.lines);
      node.append(paragraph);
      container.append(node);
    } else if (block.type === "code") {
      const pre = document.createElement("pre");
      const code = document.createElement("code");
      if (block.language) code.dataset.language = block.language;
      code.textContent = block.text;
      pre.append(code);
      container.append(pre);
    } else if (block.type === "hr") {
      container.append(document.createElement("hr"));
    }
  }
}
