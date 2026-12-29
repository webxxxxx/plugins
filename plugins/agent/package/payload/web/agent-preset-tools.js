// Agent 预设的四组工具选择器：搜索、多选徽标与三态语义。
const FALLBACK_HOST_TOOL_LIMIT = 16;

const FIELD_CONFIGS = [
  {
    key: 'tool_groups',
    label: '工具组',
    optionKey: 'tool_groups',
    itemName: '工具组',
    hint: '控制内置与宿主工具组的启用范围，不影响外部 MCP 工具。',
    modes: [
      { value: 'inherit', label: '继承插件配置' },
      { value: 'empty', label: '全部工具组' },
      { value: 'custom', label: '仅所选工具组' },
    ],
    searchPlaceholder: '搜索工具组或插件 id',
    emptyText: '没有可选的工具组',
    hostDependent: true,
    grouped: false,
  },
  {
    key: 'host_tools',
    label: '宿主工具白名单',
    optionKey: 'host_tools',
    itemName: '宿主工具',
    hint: '限制哪些宿主工具可用；不影响内置工具与外部 MCP 工具。',
    modes: [
      { value: 'inherit', label: '不限制' },
      { value: 'empty', label: '禁用全部宿主工具' },
      { value: 'custom', label: '仅允许所选' },
    ],
    searchPlaceholder: '搜索工具名、来源插件或说明',
    emptyText: '宿主工具目录当前不可用，已有选择仍会保留',
    hostDependent: true,
    grouped: true,
    allowReadBadge: true,
  },
  {
    key: 'resident_host_tools',
    label: '顶层宿主工具',
    optionKey: 'host_tools',
    itemName: '宿主工具',
    hint: '直接注册到模型顶层工具列表；其余仍可按加载策略搜索和调用。',
    modes: [
      { value: 'inherit', label: '继承插件配置' },
      { value: 'empty', label: '不使用顶层宿主工具' },
      { value: 'custom', label: '自选' },
    ],
    searchPlaceholder: '搜索工具名、来源插件或说明',
    emptyText: '宿主工具目录当前不可用，已有选择仍会保留',
    hostDependent: true,
    grouped: true,
    allowReadBadge: true,
    maxFromCatalog: true,
  },
  {
    key: 'resident_builtin_tools',
    label: '顶层内置工具',
    optionKey: 'builtin_tools',
    itemName: '内置工具',
    hint: '即使处于按需加载模式也常驻顶层；不改变工具是否注册。',
    modes: [
      { value: 'inherit', label: '继承全局策略' },
      { value: 'empty', label: '不额外常驻' },
      { value: 'custom', label: '自选' },
    ],
    searchPlaceholder: '搜索内置工具名',
    emptyText: '没有可选的内置工具',
    hostDependent: false,
    grouped: true,
  },
];

function asArray(value) {
  return Array.isArray(value) ? value : [];
}

function createPresetToolField(config, preset, catalog) {
  const rawValue = preset[config.key];
  let selected = Array.isArray(rawValue) ? rawValue.slice() : [];
  let mode = rawValue == null ? 'inherit' : rawValue.length === 0 ? 'empty' : 'custom';
  const options = asArray(catalog[config.optionKey]).filter(
    (option) => option && typeof option.id === 'string' && option.id,
  );
  const hostCatalogAvailable = catalog.host_catalog_available === true;
  const optionsComplete =
    config.key === 'resident_builtin_tools' ? options.length > 0 : hostCatalogAvailable;
  const max = config.maxFromCatalog
    ? Number(catalog.host_tool_limit) || FALLBACK_HOST_TOOL_LIMIT
    : null;

  const field = document.createElement('div');
  field.className = 'agent-settings-field agent-preset-tool-field';
  field.dataset.presetField = config.key;

  const labelEl = document.createElement('span');
  labelEl.className = 'agent-settings-label';
  labelEl.textContent = config.label;

  const modeSelect = document.createElement('select');
  modeSelect.className = 'agent-settings-input agent-preset-tool-mode';
  modeSelect.dataset.presetMode = '';
  modeSelect.setAttribute('aria-label', `${config.label}模式`);
  for (const item of config.modes) {
    const option = document.createElement('option');
    option.value = item.value;
    option.textContent = item.label;
    modeSelect.append(option);
  }
  modeSelect.value = mode;

  const picker = document.createElement('div');
  picker.className = 'agent-preset-picker';
  picker.dataset.presetPicker = '';
  picker.hidden = mode !== 'custom';

  const chips = document.createElement('div');
  chips.className = 'agent-preset-chips';
  chips.dataset.presetChips = '';

  const searchWrap = document.createElement('div');
  searchWrap.className = 'agent-preset-search-wrap';
  const search = document.createElement('input');
  search.type = 'search';
  search.autocomplete = 'off';
  search.spellcheck = false;
  search.className = 'agent-settings-input agent-preset-search';
  search.dataset.presetSearch = '';
  search.placeholder = config.searchPlaceholder;
  search.setAttribute('aria-label', `${config.label}搜索`);
  search.setAttribute('aria-expanded', 'false');
  const results = document.createElement('div');
  results.className = 'agent-preset-results';
  results.dataset.presetResults = '';
  results.hidden = true;
  results.setAttribute('role', 'list');
  searchWrap.append(search, results);

  const meta = document.createElement('div');
  meta.className = 'agent-preset-picker-meta';
  meta.dataset.presetMeta = '';
  picker.append(chips, searchWrap, meta);

  const hint = document.createElement('span');
  hint.className = 'agent-settings-hint';
  hint.textContent = config.hint;
  const errorEl = document.createElement('span');
  errorEl.className = 'agent-preset-picker-error';
  errorEl.dataset.presetError = '';
  errorEl.hidden = true;

  field.append(labelEl, modeSelect, picker, hint, errorEl);

  const aliases = (option) => [option.id, option.label].filter(Boolean);
  const findOption = (value) => options.find((option) => aliases(option).includes(value));
  const isOptionSelected = (option) =>
    aliases(option).some((alias) => selected.includes(alias));

  function validationMessage() {
    if (mode !== 'custom') return '';
    if (max && selected.length > max) {
      return `${config.label}最多选择 ${max} 个`;
    }
    if (selected.length === 0) {
      const emptyFallback = config.modes.find((item) => item.value === 'empty')?.label;
      return emptyFallback
        ? `请至少选择一个${config.itemName}，或切换为“${emptyFallback}”`
        : `请至少选择一个${config.itemName}`;
    }
    return '';
  }

  function refreshError() {
    const message = validationMessage();
    errorEl.textContent = message;
    errorEl.hidden = !message;
    return message;
  }

  function chipLabel(option) {
    return option?.label || option?.id || '';
  }

  function renderChips() {
    chips.replaceChildren();
    if (selected.length === 0) {
      const empty = document.createElement('span');
      empty.className = 'agent-preset-chips-empty';
      empty.textContent = `尚未选择${config.itemName}`;
      chips.append(empty);
    }
    for (const value of selected) {
      const option = findOption(value);
      const label = option ? chipLabel(option) : value;
      const chip = document.createElement('span');
      chip.className = 'agent-preset-chip';
      chip.dataset.presetChip = value;
      if (!option && optionsComplete) {
        chip.classList.add('is-missing');
        chip.title = `${value} 当前不在可选目录中`;
      }
      const text = document.createElement('span');
      text.className = 'agent-preset-chip-label';
      text.textContent = label;
      if (option && option.id !== option.label) {
        text.title = option.id;
      }
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'agent-preset-chip-remove';
      remove.textContent = '×';
      remove.dataset.presetRemove = value;
      remove.title = `移除 ${label}`;
      remove.setAttribute('aria-label', `移除 ${label}`);
      remove.addEventListener('click', () => {
        selected = selected.filter((item) => item !== value);
        render();
      });
      chip.append(text, remove);
      chips.append(chip);
    }
    meta.textContent = max ? `已选 ${selected.length} / ${max}` : `已选 ${selected.length} 个`;
  }

  function setResultsOpen(open) {
    results.hidden = !open;
    search.setAttribute('aria-expanded', String(open));
  }

  function availableOptions() {
    return options.filter((option) => !isOptionSelected(option));
  }

  function matchingOptions(query = search.value.trim().toLowerCase()) {
    const candidates = availableOptions();
    if (!query) return candidates;
    return candidates.filter((option) =>
      [option.id, option.label, option.group, option.group_label, option.description]
        .filter(Boolean)
        .some((value) => String(value).toLowerCase().includes(query)),
    );
  }

  function addOption(option) {
    if (!option || isOptionSelected(option)) return;
    if (max && selected.length >= max) {
      refreshError();
      setResultsOpen(true);
      return;
    }
    selected.push(option.id);
    render();
  }

  function addGroup(optionsInGroup) {
    for (const option of optionsInGroup) {
      if (isOptionSelected(option)) continue;
      if (max && selected.length >= max) break;
      selected.push(option.id);
    }
    render();
  }

  function emptyResultText(hasQuery) {
    if (!options.length) {
      if (config.hostDependent && !hostCatalogAvailable) {
        return asArray(catalog.warnings).find((warning) => typeof warning === 'string') || config.emptyText;
      }
      return config.emptyText;
    }
    return hasQuery || selected.length ? '没有可添加的匹配项' : '目录中没有更多可添加项';
  }

  function optionNode(option) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'agent-preset-option';
    button.dataset.presetOption = option.id;
    button.disabled = Boolean(max && selected.length >= max);
    button.title = option.description || option.label || option.id;
    const main = document.createElement('span');
    main.className = 'agent-preset-option-main';
    const label = document.createElement('span');
    label.className = 'agent-preset-option-label';
    label.textContent = option.label || option.id;
    main.append(label);
    if (option.id !== option.label) {
      const id = document.createElement('code');
      id.className = 'agent-preset-option-id';
      id.textContent = option.id;
      main.append(id);
    }
    if (config.allowReadBadge && typeof option.read_only === 'boolean') {
      const badge = document.createElement('span');
      badge.className = `agent-preset-option-badge ${option.read_only ? 'is-read' : 'is-write'}`;
      badge.textContent = option.read_only ? '只读' : '写';
      main.append(badge);
    }
    button.append(main);
    if (option.description) {
      const description = document.createElement('span');
      description.className = 'agent-preset-option-desc';
      description.textContent = String(option.description);
      button.append(description);
    }
    button.addEventListener('click', () => addOption(option));
    return button;
  }

  function renderResults() {
    results.replaceChildren();
    const hadQuery = search.value.trim().length > 0;
    const visible = matchingOptions();
    if (visible.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'agent-preset-no-result';
      empty.textContent = emptyResultText(hadQuery);
      results.append(empty);
      return;
    }
    const groups = [];
    const groupMap = new Map();
    for (const option of visible) {
      const key = option.group || '';
      let group = groupMap.get(key);
      if (!group) {
        group = {
          id: key,
          label: option.group_label || key,
          options: [],
        };
        groupMap.set(key, group);
        groups.push(group);
      }
      group.options.push(option);
    }
    for (const group of groups) {
      const groupEl = document.createElement('div');
      groupEl.className = 'agent-preset-result-group';
      if (config.grouped && group.id) {
        const head = document.createElement('div');
        head.className = 'agent-preset-result-group-head';
        const title = document.createElement('span');
        title.className = 'agent-preset-group-title';
        const label = document.createElement('span');
        label.textContent = group.label;
        title.append(label);
        if (group.label !== group.id) {
          const id = document.createElement('code');
          id.textContent = group.id;
          title.append(id);
        }
        const addAll = document.createElement('button');
        addAll.type = 'button';
        addAll.className = 'agent-preset-addall';
        addAll.dataset.presetAddGroup = group.id;
        addAll.textContent = `全选本组 (${group.options.length})`;
        addAll.disabled = Boolean(max && selected.length >= max);
        addAll.addEventListener('click', () => addGroup(group.options));
        head.append(title, addAll);
        groupEl.append(head);
      }
      for (const option of group.options) groupEl.append(optionNode(option));
      results.append(groupEl);
    }
  }

  function render() {
    picker.hidden = mode !== 'custom';
    if (picker.hidden) {
      setResultsOpen(false);
      search.value = '';
    }
    renderChips();
    renderResults();
    refreshError();
  }

  modeSelect.addEventListener('change', () => {
    mode = modeSelect.value;
    render();
    if (mode === 'custom') search.focus();
  });
  search.addEventListener('focus', () => {
    setResultsOpen(true);
    renderResults();
  });
  search.addEventListener('input', () => {
    setResultsOpen(true);
    renderResults();
  });
  search.addEventListener('blur', () => {
    setTimeout(() => {
      if (!picker.contains(document.activeElement)) setResultsOpen(false);
    }, 100);
  });
  search.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      setResultsOpen(false);
      search.blur();
    }
  });
  results.addEventListener('mousedown', (event) => event.preventDefault());
  picker.addEventListener('focusout', () => {
    setTimeout(() => {
      if (!picker.contains(document.activeElement)) setResultsOpen(false);
    }, 100);
  });

  render();

  return {
    element: field,
    validate: refreshError,
    value() {
      if (mode === 'inherit') return null;
      if (mode === 'empty') return [];
      return selected.slice();
    },
  };
}

export function createPresetToolPickers(preset, toolOptions) {
  const catalog = toolOptions && typeof toolOptions === 'object' ? toolOptions : {};
  const fields = {};
  const controllers = {};
  for (const config of FIELD_CONFIGS) {
    const controller = createPresetToolField(config, preset ?? {}, catalog);
    fields[config.key] = controller.element;
    controllers[config.key] = controller;
  }
  return {
    fields,
    values() {
      const values = {};
      for (const config of FIELD_CONFIGS) {
        values[config.key] = controllers[config.key].value();
      }
      return values;
    },
    validate() {
      for (const config of FIELD_CONFIGS) {
        const error = controllers[config.key].validate();
        if (error) return error;
      }
      return '';
    },
  };
}
