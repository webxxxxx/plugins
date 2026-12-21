// 安全的自包含 Markdown 渲染组件。
// 只输出受控的 HTML 标签；所有文本先转义，URL 走白名单，不接受原始 HTML。

const COPY_ICON = '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 9h11v11H9zM5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1"/></svg>';

const ESCAPES = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&#39;',
};

export function escapeHtml(value) {
  return String(value ?? '').replace(/[&<>"']/g, (char) => ESCAPES[char] ?? char);
}

function sanitizeUrl(raw, image) {
  const url = String(raw ?? '').trim();
  if (!url) return '';
  if (/^(https?:|mailto:|#|\/|\.{1,2}\/)/i.test(url)) {
    if (image && !/^(https?:|\/|\.{1,2}\/)/i.test(url)) return '';
    return url;
  }
  return '';
}

function isSafeAttrUrl(url) {
  return url !== '' && !/[\u0000-\u001f\u007f]/.test(url);
}

function mathInlineHtml(raw, display) {
  return `<span class="agent-math-inline${display ? ' agent-math-display' : ''}" data-math-kind="${display ? 'block' : 'inline'}">${escapeHtml(raw)}</span>`;
}

function mathBlockHtml(raw) {
  return `<div class="agent-math-block" data-math-kind="block">${escapeHtml(raw)}</div>`;
}

function consumeDisplayMath(lines, start) {
  const line = lines[start] ?? '';
  const trimmed = line.trim();
  let marker = '';
  let close = '';
  if (trimmed.startsWith('$$')) {
    marker = '$$';
    close = '$$';
  } else if (trimmed.startsWith('\\[')) {
    marker = '\\[';
    close = '\\]';
  } else {
    return null;
  }
  const openAt = line.indexOf(marker);
  const body = [];
  const first = line.slice(openAt + marker.length);
  let index = start;
  let found = false;
  const closeAt = first.indexOf(close);
  if (closeAt >= 0) {
    body.push(first.slice(0, closeAt));
    found = true;
    index += 1;
  } else {
    body.push(first);
    index += 1;
    while (index < lines.length) {
      const position = lines[index].indexOf(close);
      if (position >= 0) {
        body.push(lines[index].slice(0, position));
        found = true;
        index += 1;
        break;
      }
      body.push(lines[index]);
      index += 1;
    }
  }
  if (!found) return null;
  const raw = `${marker}${body.join('\n')}${close}`;
  return { html: mathBlockHtml(raw), index };
}

function renderInline(source, depth = 0) {
  if (depth > 4) return escapeHtml(source);
  const placeholders = [];
  const stash = (html) => {
    placeholders.push(html);
    return `\u0001${placeholders.length - 1}\u0001`;
  };
  let working = String(source ?? '');
  working = working.replace(/`([^`\n]+)`/g, (_, code) => stash(`<code>${escapeHtml(code)}</code>`));
  // 公式放在代码之后、转义之前保护：\(...\) 行内、\[...\] 与 $$...$$ 块级、
  // $...$ 行内；原始写法保留为文本，由 formula 内容扩展用 KaTeX 渲染。
  working = working.replace(/\\\[([\s\S]*?)\\\]/g, (_, body) => stash(mathInlineHtml(`\\[${body}\\]`, true)));
  working = working.replace(/\\\(([\s\S]*?)\\\)/g, (_, body) => stash(mathInlineHtml(`\\(${body}\\)`, false)));
  working = working.replace(/\$\$([\s\S]*?)\$\$/g, (_, body) => stash(mathInlineHtml(`$$${body}$$`, true)));
  working = working.replace(/\$(?!\$)([^\s$](?:[^$\n]*?[^\s$])?)\$(?!\$)/g, (whole, body) => {
    if (/^\d/.test(body)) return whole;
    return stash(mathInlineHtml(`$${body}$`, false));
  });
  working = working.replace(
    /!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g,
    (whole, alt, url) => {
      const safe = sanitizeUrl(url, true);
      if (!safe || !isSafeAttrUrl(safe)) return whole;
      return stash(
        `<img src="${escapeHtml(safe)}" alt="${escapeHtml(alt)}" loading="lazy">`,
      );
    },
  );
  working = working.replace(
    /\[([^\]]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g,
    (whole, label, url) => {
      const safe = sanitizeUrl(url, false);
      if (!safe || !isSafeAttrUrl(safe)) return whole;
      return stash(
        `<a href="${escapeHtml(safe)}" target="_blank" rel="noopener noreferrer">${renderInline(label, depth + 1)}</a>`,
      );
    },
  );
  working = escapeHtml(working);
  working = working
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/__([^_]+)__/g, '<strong>$1</strong>')
    .replace(/~~([^~]+)~~/g, '<del>$1</del>')
    .replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<em>$2</em>')
    .replace(/(^|[^\w])_([^_\n]+)_/g, '$1<em>$2</em>');
  for (let index = placeholders.length - 1; index >= 0; index -= 1) {
    working = working.split(`\u0001${index}\u0001`).join(placeholders[index]);
  }
  return working;
}

function indentOf(line) {
  const match = line.match(/^\s*/);
  return match ? match[0].replace(/\t/g, '    ').length : 0;
}

function listMatch(line) {
  const match = line.match(/^(\s*)([-*+]|(\d+)[.)])\s+(.*)$/);
  if (!match) return null;
  return {
    indent: match[1].replace(/\t/g, '    ').length,
    ordered: Boolean(match[3]),
    text: match[4],
  };
}

function parseList(lines, start, depth = 0) {
  const first = listMatch(lines[start]);
  if (!first) return null;
  const ordered = first.ordered;
  const baseIndent = first.indent;
  const items = [];
  let index = start;
  while (index < lines.length) {
    const match = listMatch(lines[index]);
    if (!match) break;
    if (match.indent < baseIndent) break;
    if (match.indent > baseIndent) {
      const nested = parseList(lines, index, depth + 1);
      if (!nested) break;
      if (items.length > 0) items[items.length - 1].children.push(nested.html);
      index = nested.index;
      continue;
    }
    let text = match.text;
    let checkbox = '';
    const task = text.match(/^\[([ xX])\]\s+(.*)$/);
    if (task) {
      checkbox = `<input type="checkbox" disabled ${task[1].toLowerCase() === 'x' ? 'checked' : ''}> `;
      text = task[2];
    }
    items.push({ html: `<li>${checkbox}${renderInline(text)}`, children: [] });
    index += 1;
    while (index < lines.length && lines[index].trim() !== '' && !listMatch(lines[index])) {
      if (/^(\s*)(#{1,6}\s|```|~~~|>|\|)/.test(lines[index])) break;
      const math = consumeDisplayMath(lines, index);
      if (math) {
        items[items.length - 1].html += math.html;
        index = math.index;
        continue;
      }
      items[items.length - 1].html += `<br>${renderInline(lines[index].trim())}`;
      index += 1;
    }
  }
  const tag = ordered ? 'ol' : 'ul';
  const body = items
    .map((item) => `${item.html}${item.children.join('')}</li>`)
    .join('');
  return { html: `<${tag} class="md-list">${body}</${tag}>`, index };
}

function splitTableRow(line) {
  let trimmed = line.trim();
  if (trimmed.startsWith('|')) trimmed = trimmed.slice(1);
  if (trimmed.endsWith('|')) trimmed = trimmed.slice(0, -1);
  return trimmed.split('|').map((cell) => cell.trim());
}

function isTableSeparator(line) {
  const cells = splitTableRow(line);
  return cells.length > 0 && cells.every((cell) => /^:?-{3,}:?$/.test(cell));
}

function parseTable(lines, start) {
  if (start + 1 >= lines.length) return null;
  if (!lines[start].includes('|') || !isTableSeparator(lines[start + 1])) return null;
  const header = splitTableRow(lines[start]);
  const separators = splitTableRow(lines[start + 1]);
  const align = separators.map((cell) => {
    const left = cell.startsWith(':');
    const right = cell.endsWith(':');
    if (left && right) return 'center';
    if (right) return 'right';
    return left ? 'left' : '';
  });
  let index = start + 2;
  const rows = [];
  while (index < lines.length && lines[index].trim() !== '' && lines[index].includes('|')) {
    rows.push(splitTableRow(lines[index]));
    index += 1;
  }
  const cell = (tag, value, column) => {
    const alignAttr = align[column] ? ` style="text-align:${align[column]}"` : '';
    return `<${tag}${alignAttr}>${renderInline(value ?? '')}</${tag}>`;
  };
  const head = `<thead><tr>${header.map((value, column) => cell('th', value, column)).join('')}</tr></thead>`;
  const body = `<tbody>${rows
    .map(
      (row) =>
        `<tr>${header
          .map((_, column) => cell('td', row[column] ?? '', column))
          .join('')}</tr>`,
    )
    .join('')}</tbody>`;
  return { html: `<div class="md-table-wrap"><table>${head}${body}</table></div>`, index };
}

function isBlockStart(lines, index) {
  const line = lines[index];
  if (/^\s*(\$\$|\\\[)/.test(line)) return true;
  if (/^\s*(```|~~~)/.test(line)) return true;
  if (/^\s*#{1,6}\s+/.test(line)) return true;
  if (/^\s*>/.test(line)) return true;
  if (/^\s*([-*+]|\d+[.)])\s+/.test(line)) return true;
  if (/^\s*((-\s*){3,}|(\*\s*){3,}|(_\s*){3,})$/.test(line)) return true;
  if (line.includes('|') && index + 1 < lines.length && isTableSeparator(lines[index + 1])) {
    return true;
  }
  return false;
}

const CODE_KEYWORDS = new Set([
  'fn', 'let', 'mut', 'pub', 'struct', 'enum', 'impl', 'trait', 'use', 'mod', 'match',
  'if', 'else', 'for', 'while', 'loop', 'return', 'async', 'await', 'const', 'function',
  'class', 'import', 'from', 'export', 'def', 'lambda', 'None', 'True', 'False', 'true',
  'false', 'null', 'var', 'type', 'interface', 'package', 'func', 'go', 'defer', 'select',
  'case', 'switch', 'break', 'continue', 'in', 'not', 'and', 'or', 'new', 'this', 'self',
]);

function highlightCode(source, language) {
  const lang = String(language ?? '').toLowerCase();
  if (!lang || ['text', 'plain', 'plaintext', 'txt'].includes(lang)) return escapeHtml(source);
  const pattern = /(\/\/[^\n]*|\/\*[\s\S]*?\*\/|#[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|\b\d+(?:\.\d+)?\b|[A-Za-z_$][\w$]*)/g;
  let html = '';
  let last = 0;
  for (const match of source.matchAll(pattern)) {
    const token = match[0];
    const index = match.index ?? 0;
    html += escapeHtml(source.slice(last, index));
    let kind = '';
    if (token.startsWith('//') || token.startsWith('/*') || token.startsWith('#')) kind = 'comment';
    else if (/^["'`]/.test(token)) kind = 'string';
    else if (/^\d/.test(token)) kind = 'number';
    else if (CODE_KEYWORDS.has(token)) kind = 'keyword';
    html += kind ? `<span class="md-tok-${kind}">${escapeHtml(token)}</span>` : escapeHtml(token);
    last = index + token.length;
  }
  html += escapeHtml(source.slice(last));
  return html;
}

function renderBlocks(lines, depth = 0) {
  let html = '';
  let index = 0;
  while (index < lines.length) {
    const line = lines[index];
    if (line.trim() === '') {
      index += 1;
      continue;
    }
    const math = consumeDisplayMath(lines, index);
    if (math) {
      html += math.html;
      index = math.index;
      continue;
    }
    const fence = line.match(/^\s*(```|~~~)\s*([^\s`]*)\s*$/);
    if (fence) {
      const marker = fence[1];
      const language = (fence[2] || '').replace(/[^A-Za-z0-9_+#.-]/g, '');
      index += 1;
      const code = [];
      while (index < lines.length && !new RegExp(`^\\s*${marker}\\s*$`).test(lines[index])) {
        code.push(lines[index]);
        index += 1;
      }
      if (index < lines.length) index += 1;
      html += `<div class="md-code-block"><div class="md-code-head"><span class="md-code-lang">${escapeHtml(language || 'text')}</span><button type="button" class="md-copy" title="复制代码" aria-label="复制代码">${COPY_ICON}</button></div><pre><code>${highlightCode(code.join('\n'), language)}</code></pre></div>`;
      continue;
    }
    const heading = line.match(/^\s*(#{1,6})\s+(.*?)\s*#*\s*$/);
    if (heading) {
      const level = heading[1].length;
      html += `<h${level}>${renderInline(heading[2])}</h${level}>`;
      index += 1;
      continue;
    }
    if (/^\s*((-\s*){3,}|(\*\s*){3,}|(_\s*){3,})$/.test(line)) {
      html += '<hr>';
      index += 1;
      continue;
    }
    if (/^\s*>/.test(line)) {
      const quoted = [];
      while (index < lines.length && /^\s*>/.test(lines[index])) {
        quoted.push(lines[index].replace(/^\s*>\s?/, ''));
        index += 1;
      }
      html += `<blockquote>${renderBlocks(quoted, depth + 1)}</blockquote>`;
      continue;
    }
    if (depth < 8 && listMatch(line)) {
      const list = parseList(lines, index, depth);
      if (list) {
        html += list.html;
        index = list.index;
        continue;
      }
    }
    if (depth < 8) {
      const table = parseTable(lines, index);
      if (table) {
        html += table.html;
        index = table.index;
        continue;
      }
    }
    const paragraph = [];
    while (index < lines.length && lines[index].trim() !== '') {
      if (paragraph.length > 0 && isBlockStart(lines, index)) break;
      paragraph.push(lines[index]);
      index += 1;
    }
    html += `<p>${renderInline(paragraph.join('\n')).replace(/\n/g, '<br>')}</p>`;
  }
  return html;
}

/** 把 Markdown 文本渲染成安全 HTML（无脚本、无原始 HTML）。 */
export function renderMarkdown(source) {
  const lines = String(source ?? '')
    .replace(/\r\n?/g, '\n')
    .split('\n');
  const html = renderBlocks(lines);
  return html || '<p></p>';
}
