// Safe Markdown for the plugin detail view.
//
// The text comes from a vendor page, so it is treated as untrusted input:
// every string reaches the DOM through `textContent`, raw HTML is rendered as
// text, and a link/image URL only survives if it resolves to http(s) (images:
// https only). There is no `innerHTML` anywhere in this module.
//
// `parseMarkdown` is deliberately small: headings, paragraphs, lists, fenced
// code, blockquotes and rules cover what plugin READMEs use. Tables and nested
// lists are left as text rather than half-rendered.

const MAX_LINES = 4000;

/** Resolve `raw` against `baseUrl`; return null for anything but http(s). */
export function safeHref(raw, baseUrl) {
  if (!raw || typeof raw !== 'string') return null;
  let url;
  try {
    url = new URL(raw, baseUrl || undefined);
  } catch (_) {
    return null;
  }
  if (url.protocol !== 'https:' && url.protocol !== 'http:') return null;
  return url.href;
}

/**
 * The issue tracker behind a plugin detail page: the GitHub repository's
 * `/issues`, taken from the first candidate that names a repository. The
 * homepage is the best source; a release download URL sits on the same repo, so
 * it answers when the catalog has no homepage. A tree/blob path keeps the repo
 * root (`/owner/repo/tree/main/...` -> `/owner/repo/issues`), and a non-GitHub
 * host or a bare user page yields null instead of a guessed 404.
 */
export function issuesUrl(...candidates) {
  for (const candidate of candidates) {
    const href = safeHref(candidate);
    if (!href) continue;
    let url;
    try {
      url = new URL(href);
    } catch (_) {
      continue;
    }
    if (url.hostname !== 'github.com' && url.hostname !== 'www.github.com') continue;
    const parts = url.pathname.split('/').filter(Boolean);
    if (parts.length < 2) continue;
    return 'https://github.com/' + parts[0] + '/' + parts[1] + '/issues';
  }
  return null;
}

function safeImageSrc(raw, baseUrl) {
  const href = safeHref(raw, baseUrl);
  if (!href) return null;
  return href.startsWith('https://') ? href : null;
}

/**
 * Split Markdown into blocks. Inline markup stays as text; the renderer parses
 * it per block so a malformed inline token cannot swallow the document.
 */
export function parseMarkdown(text, baseUrl) {
  const lines = String(text == null ? '' : text)
    .replace(/\r\n?/g, '\n')
    .split('\n');
  const truncated = lines.length > MAX_LINES;
  const visible = truncated ? lines.slice(0, MAX_LINES) : lines;
  const blocks = [];
  let index = 0;

  while (index < visible.length) {
    const line = visible[index];

    const fence = line.match(/^\s*(```|~~~)\s*([A-Za-z0-9_+-]*)\s*$/);
    if (fence) {
      const marker = fence[1];
      const language = fence[2];
      const body = [];
      index += 1;
      while (index < visible.length && !visible[index].trim().startsWith(marker)) {
        body.push(visible[index]);
        index += 1;
      }
      if (index < visible.length) index += 1;
      blocks.push({ type: 'code', text: body.join('\n'), language });
      continue;
    }

    const heading = line.match(/^(#{1,6})\s+(.*)$/);
    if (heading) {
      blocks.push({
        type: 'heading',
        level: heading[1].length,
        text: heading[2].trim(),
      });
      index += 1;
      continue;
    }

    if (/^\s*([-*_])\1{2,}\s*$/.test(line)) {
      blocks.push({ type: 'rule' });
      index += 1;
      continue;
    }

    if (/^\s*>\s?/.test(line)) {
      const quote = [];
      while (index < visible.length && /^\s*>\s?/.test(visible[index])) {
        quote.push(visible[index].replace(/^\s*>\s?/, ''));
        index += 1;
      }
      blocks.push({ type: 'quote', text: quote.join(' ') });
      continue;
    }

    const item = line.match(/^\s*([-*+]|\d+[.)])\s+(.*)$/);
    if (item) {
      const ordered = /\d/.test(item[1]);
      const items = [];
      while (index < visible.length) {
        const next = visible[index].match(/^\s*([-*+]|\d+[.)])\s+(.*)$/);
        if (!next) break;
        items.push(next[2].trim());
        index += 1;
      }
      blocks.push({ type: 'list', ordered, items });
      continue;
    }

    // GFM table: a `|` row immediately followed by the `|---|` separator.
    // Without this a README table renders as a wall of pipes (#36).
    if (
      /^\s*\|/.test(line) &&
      index + 1 < visible.length &&
      TABLE_SEPARATOR.test(visible[index + 1])
    ) {
      const header = splitTableRow(line);
      index += 2;
      const rows = [];
      while (index < visible.length && /^\s*\|/.test(visible[index])) {
        rows.push(splitTableRow(visible[index]));
        index += 1;
      }
      blocks.push({ type: 'table', header, rows });
      continue;
    }

    if (!line.trim()) {
      index += 1;
      continue;
    }

    const paragraph = [];
    while (index < visible.length) {
      const current = visible[index];
      if (!current.trim()) break;
      if (/^\s*(```|~~~)/.test(current)) break;
      if (/^#{1,6}\s+/.test(current)) break;
      if (/^\s*>\s?/.test(current)) break;
      if (/^\s*([-*+]|\d+[.)])\s+/.test(current)) break;
      if (/^\s*([-*_])\1{2,}\s*$/.test(current)) break;
      paragraph.push(current.trim());
      index += 1;
    }
    if (paragraph.length) {
      blocks.push({ type: 'paragraph', text: paragraph.join(' ') });
    }
    if (index === 0) index += 1; // never spin on an unrecognised line
  }

  return { blocks, truncated };
}

const TABLE_SEPARATOR = /^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)+\|?\s*$/;

/** One `| a | b |` line as cells; `\|` stays inside a cell. */
function splitTableRow(line) {
  const text = line.trim().replace(/^\|/, '').replace(/\|$/, '');
  const cells = [];
  let cell = '';
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (char === '\\' && text[index + 1] === '|') {
      cell += '|';
      index += 1;
      continue;
    }
    if (char === '|') {
      cells.push(cell.trim());
      cell = '';
      continue;
    }
    cell += char;
  }
  cells.push(cell.trim());
  return cells;
}

const INLINE = /(!?\[[^\]]*\]\([^)\s]+\)|\*\*[^*]+\*\*|`[^`]+`|\*[^*]+\*)/g;

function appendInline(parent, text, baseUrl) {
  const pattern = new RegExp(INLINE.source, 'g');
  let last = 0;
  let match;
  while ((match = pattern.exec(text)) !== null) {
    if (match.index > last) {
      parent.appendChild(document.createTextNode(text.slice(last, match.index)));
    }
    const token = match[0];
    const image = token.match(/^!\[([^\]]*)\]\(([^)]+)\)$/);
    if (image) {
      const src = safeImageSrc(image[2], baseUrl);
      if (src) {
        const img = document.createElement('img');
        img.className = 'markdown-image';
        img.src = src;
        img.alt = image[1];
        img.loading = 'lazy';
        img.referrerPolicy = 'no-referrer';
        parent.appendChild(img);
      } else {
        parent.appendChild(document.createTextNode(token));
      }
      last = pattern.lastIndex;
      continue;
    }
    const link = token.match(/^\[([^\]]*)\]\(([^)]+)\)$/);
    if (link) {
      const href = safeHref(link[2], baseUrl);
      if (href) {
        const anchor = document.createElement('a');
        anchor.href = href;
        anchor.textContent = link[1];
        anchor.target = '_blank';
        anchor.rel = 'noopener noreferrer';
        anchor.referrerPolicy = 'no-referrer';
        parent.appendChild(anchor);
      } else {
        parent.appendChild(document.createTextNode(token));
      }
      last = pattern.lastIndex;
      continue;
    }
    const bold = token.match(/^\*\*([^*]+)\*\*$/);
    if (bold) {
      const strong = document.createElement('strong');
      appendInline(strong, bold[1], baseUrl);
      parent.appendChild(strong);
      last = pattern.lastIndex;
      continue;
    }
    const code = token.match(/^`([^`]+)`$/);
    if (code) {
      const element = document.createElement('code');
      element.textContent = code[1];
      parent.appendChild(element);
      last = pattern.lastIndex;
      continue;
    }
    const italic = token.match(/^\*([^*]+)\*$/);
    if (italic) {
      const element = document.createElement('em');
      appendInline(element, italic[1], baseUrl);
      parent.appendChild(element);
      last = pattern.lastIndex;
      continue;
    }
    parent.appendChild(document.createTextNode(token));
    last = pattern.lastIndex;
  }
  if (last < text.length) {
    parent.appendChild(document.createTextNode(text.slice(last)));
  }
}

/** Render `text` into `container`. Returns `{truncated}`. */
export function renderMarkdown(container, text, baseUrl) {
  const { blocks, truncated } = parseMarkdown(text, baseUrl);
  container.replaceChildren();

  for (const block of blocks) {
    if (block.type === 'heading') {
      const level = Math.min(6, Math.max(2, block.level + 1));
      const heading = document.createElement('h' + level);
      appendInline(heading, block.text, baseUrl);
      container.appendChild(heading);
    } else if (block.type === 'code') {
      const pre = document.createElement('pre');
      const code = document.createElement('code');
      code.textContent = block.text;
      pre.appendChild(code);
      container.appendChild(pre);
    } else if (block.type === 'list') {
      const list = document.createElement(block.ordered ? 'ol' : 'ul');
      for (const item of block.items) {
        const li = document.createElement('li');
        appendInline(li, item, baseUrl);
        list.appendChild(li);
      }
      container.appendChild(list);
    } else if (block.type === 'quote') {
      const quote = document.createElement('blockquote');
      appendInline(quote, block.text, baseUrl);
      container.appendChild(quote);
    } else if (block.type === 'table') {
      const table = document.createElement('table');
      table.className = 'markdown-table';
      const head = document.createElement('thead');
      const headRow = document.createElement('tr');
      for (const cell of block.header) {
        const th = document.createElement('th');
        appendInline(th, cell, baseUrl);
        headRow.appendChild(th);
      }
      head.appendChild(headRow);
      table.appendChild(head);
      const body = document.createElement('tbody');
      for (const row of block.rows) {
        const tr = document.createElement('tr');
        for (const cell of row) {
          const td = document.createElement('td');
          appendInline(td, cell, baseUrl);
          tr.appendChild(td);
        }
        body.appendChild(tr);
      }
      table.appendChild(body);
      // Narrow screens scroll a wide table instead of squeezing every cell.
      const wrap = document.createElement('div');
      wrap.className = 'markdown-table-wrap';
      wrap.appendChild(table);
      container.appendChild(wrap);
    } else if (block.type === 'rule') {
      container.appendChild(document.createElement('hr'));
    } else {
      const paragraph = document.createElement('p');
      appendInline(paragraph, block.text, baseUrl);
      container.appendChild(paragraph);
    }
  }

  if (truncated) {
    const note = document.createElement('p');
    note.className = 'muted';
    note.textContent = '内容过长，已截断；打开原文查看完整内容。';
    container.appendChild(note);
  }
  return { truncated };
}
