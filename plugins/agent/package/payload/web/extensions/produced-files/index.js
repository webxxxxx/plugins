// 内置内容扩展：每轮改动文件列表。只从本轮工具入参统计，
// 不解析正文、不调用模型，也不写入模型上下文。

const MAX_VISIBLE = 5;

function parseToolArguments(call) {
  const raw = call?.arguments;
  if (raw && typeof raw === 'object') return raw;
  if (typeof raw !== 'string' || !raw.trim()) return null;
  try {
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

function normalizeToolName(value) {
  return String(value ?? '')
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '_')
    .replace(/^_+|_+$/g, '');
}

function filePathFromCall(call) {
  const name = normalizeToolName(call?.name);
  const args = parseToolArguments(call);
  if (name === 'write_file' || name === 'edit_file') {
    return typeof args?.path === 'string' ? args.path.trim() : '';
  }
  if (name === 'svelte_file_write' || name.endsWith('_svelte_file_write')) {
    const workspace =
      typeof args?.workspace === 'string'
        ? args.workspace.trim().replace(/\\/g, '/').replace(/\/+$/, '')
        : '';
    const pageName = typeof args?.name === 'string' ? args.name.trim() : '';
    const dir = args?.kind === 'component' ? 'components' : args?.kind === 'page' ? 'pages' : '';
    if (workspace && pageName && dir) {
      return `${workspace}/webxui/${dir}/${pageName}.svelte`;
    }
  }
  return '';
}

function unwrapToolCalls(toolCalls, depth = 0) {
  if (!Array.isArray(toolCalls) || depth > 4) return [];
  const calls = [];
  for (const call of toolCalls) {
    const name = normalizeToolName(call?.name);
    const args = parseToolArguments(call);
    if (name === 'tools_call' && typeof args?.name === 'string') {
      calls.push(...unwrapToolCalls([{ name: args.name, arguments: args.arguments }], depth + 1));
      continue;
    }
    if (name === 'batch' && Array.isArray(args?.calls)) {
      calls.push(...unwrapToolCalls(args.calls, depth + 1));
      continue;
    }
    calls.push(call);
  }
  return calls;
}

/** 按工具入参顺序提取本轮改过或新增的文件（去重）。 */
export function turnFilesFromCalls(toolCalls) {
  const paths = [];
  for (const call of unwrapToolCalls(toolCalls)) {
    const filePath = filePathFromCall(call);
    if (filePath && !paths.includes(filePath)) paths.push(filePath);
  }
  return paths;
}

/** 过滤回合内已删除的临时文件；没有检查能力或检查异常时保守保留。 */
export async function existingTurnFiles(paths, fileExists) {
  if (typeof fileExists !== 'function' || paths.length === 0) return paths;
  const checks = await Promise.all(
    paths.map(async (filePath) => {
      try {
        const result = await fileExists(filePath);
        return result !== false && result?.exists !== false;
      } catch {
        return true;
      }
    }),
  );
  return paths.filter((_path, index) => checks[index]);
}

function shortPath(filePath, workspace) {
  let path = String(filePath ?? '').replace(/\\/g, '/');
  const root = String(workspace ?? '')
    .replace(/\\/g, '/')
    .replace(/\/+$/, '');
  if (root && path.toLowerCase().startsWith(`${root.toLowerCase()}/`)) {
    path = path.slice(root.length + 1);
  }
  const index = path.lastIndexOf('/');
  return {
    name: index >= 0 ? path.slice(index + 1) : path,
    dir: index >= 0 ? path.slice(0, index + 1) : '',
  };
}

function createRow(filePath, context) {
  const row = document.createElement('div');
  row.className = 'agent-turn-file';
  if (typeof context.renderIcon === 'function') {
    const icon = document.createElement('span');
    icon.className = 'agent-turn-file-icon';
    const rendered = context.renderIcon('file', 13);
    if (rendered instanceof Node) icon.append(rendered);
    row.append(icon);
  }
  const open = document.createElement('button');
  open.type = 'button';
  open.className = 'agent-turn-file-open';
  open.title = filePath;
  const parts = shortPath(filePath, context.workspace);
  const name = document.createElement('span');
  name.className = 'agent-turn-file-name';
  name.textContent = parts.name;
  open.append(name);
  if (parts.dir) {
    const dir = document.createElement('span');
    dir.className = 'agent-turn-file-dir';
    dir.textContent = parts.dir;
    open.append(dir);
  }
  open.addEventListener('click', (event) => {
    event.preventDefault();
    context.actions?.openFile?.(filePath);
  });
  row.append(open);
  if (context.revealSupported !== false) {
    const reveal = document.createElement('button');
    reveal.type = 'button';
    reveal.className = 'agent-turn-file-reveal';
    reveal.title = '在资源管理器中定位';
    reveal.setAttribute('aria-label', `在资源管理器中定位 ${filePath}`);
    if (typeof context.renderIcon === 'function') {
      const rendered = context.renderIcon('locate', 12);
      if (rendered instanceof Node) reveal.append(rendered);
    } else {
      reveal.textContent = '定位';
    }
    reveal.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      context.actions?.revealFile?.(filePath);
    });
    row.append(reveal);
  }
  return row;
}

export const turnFilesEnhancer = {
  id: 'produced-files',
  accepts: ['turn'],
  isActive(context) {
    return (
      context.turnCompleted !== false &&
      turnFilesFromCalls(context.toolCalls).length > 0
    );
  },
  async render(context) {
    if (context.turnCompleted === false) return null;
    const paths = await existingTurnFiles(
      turnFilesFromCalls(context.toolCalls),
      context.actions?.fileExists,
    );
    if (paths.length === 0) return null;
    const box = document.createElement('div');
    box.className = 'agent-turn-files';
    const title = document.createElement('div');
    title.className = 'agent-turn-files-title';
    title.textContent = `改动文件 ${paths.length} 个`;
    box.append(title);
    const list = document.createElement('div');
    list.className = 'agent-turn-files-list';
    const rows = paths.map((path) => createRow(path, context));
    for (const row of rows.slice(0, MAX_VISIBLE)) list.append(row);
    const hiddenRows = rows.slice(MAX_VISIBLE);
    box.append(list);
    if (hiddenRows.length > 0) {
      const more = document.createElement('button');
      more.type = 'button';
      more.className = 'agent-turn-files-more';
      let expanded = false;
      const sync = () => {
        more.textContent = expanded
          ? '收起'
          : `展开全部（还有 ${hiddenRows.length} 个）`;
      };
      more.addEventListener('click', () => {
        expanded = !expanded;
        if (expanded) list.append(...hiddenRows);
        else for (const row of hiddenRows) row.remove();
        sync();
      });
      sync();
      box.append(more);
    }
    return box;
  },
};

export default {
  activate(context) {
    return context.content.register({ ...turnFilesEnhancer });
  },
};
