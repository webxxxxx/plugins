// 产出文件增强器：只识别当前回合 write_file/edit_file 产出的文件。
// 完整路径始终命中；裸文件名只在所有产出文件中唯一时命中，歧义时保持原文。

const preparedCache = new WeakMap();

function baseName(filePath) {
  const parts = String(filePath ?? '').split(/[\\/]/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : String(filePath ?? '');
}

function escapeRegExp(value) {
  return String(value).replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function prepareMapping(filePaths) {
  if (!Array.isArray(filePaths) || filePaths.length === 0) {
    return { mapping: new Map(), pattern: null };
  }
  const cached = preparedCache.get(filePaths);
  if (cached) return cached;
  const paths = [];
  const mapping = new Map();
  const basenameCounts = new Map();
  for (const raw of filePaths) {
    const path = String(raw ?? '').trim();
    if (!path || paths.includes(path)) continue;
    paths.push(path);
    mapping.set(path, path);
    const name = baseName(path);
    if (name) basenameCounts.set(name, (basenameCounts.get(name) ?? 0) + 1);
  }
  for (const [name, count] of basenameCounts) {
    if (count !== 1 || mapping.has(name)) continue;
    const path = paths.find((item) => baseName(item) === name);
    if (path) mapping.set(name, path);
  }
  const keys = [...mapping.keys()].sort((left, right) => right.length - left.length);
  const pattern =
    keys.length > 0 ? new RegExp(keys.map(escapeRegExp).join('|'), 'g') : null;
  const prepared = { mapping, pattern };
  preparedCache.set(filePaths, prepared);
  return prepared;
}

/** 在文本中查找产出文件引用；返回按位置排序的匹配区间。 */
export function findFileMentions(text, filePaths) {
  const source = String(text ?? '');
  const { mapping, pattern } = prepareMapping(filePaths);
  if (!pattern || !source) return [];
  const matches = [];
  pattern.lastIndex = 0;
  let match;
  while ((match = pattern.exec(source)) !== null) {
    if (match[0].length === 0) {
      pattern.lastIndex += 1;
      continue;
    }
    const start = match.index;
    const end = start + match[0].length;
    const before = start > 0 ? source[start - 1] : '';
    const after = end < source.length ? source[end] : '';
    const boundary = /[A-Za-z0-9_.\-\\/]/;
    if ((before && boundary.test(before)) || (after && boundary.test(after))) {
      continue;
    }
    const path = mapping.get(match[0]);
    if (!path) continue;
    matches.push({ start, end, path, label: match[0] });
  }
  return matches;
}

export const producedFilesEnhancer = {
  id: 'produced-files',
  priority: 20,
  accepts: ['text'],
  isActive(context) {
    return Array.isArray(context.filePaths) && context.filePaths.length > 0;
  },
  detect(unit, context) {
    return findFileMentions(unit.text, context.filePaths);
  },
  render(match, context) {
    if (typeof context.renderFileChip !== 'function') return null;
    const chip = context.renderFileChip(match.path, match.label);
    if (chip?.classList) chip.classList.add('inline');
    return chip;
  },
};
