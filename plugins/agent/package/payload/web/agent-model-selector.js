const ICON_PATHS = {
  chevronDown: 'M6 9l6 6 6-6',
  check: 'M20 6L9 17l-5-5',
};

function iconSvg(name, size = 12) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('width', String(size));
  svg.setAttribute('height', String(size));
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '1.8');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  path.setAttribute('d', ICON_PATHS[name] ?? ICON_PATHS.chevronDown);
  svg.append(path);
  return svg;
}

function createMenuController({ button, className, ariaLabel, emptyText, build }) {
  let menu = null;

  function ensureMenu() {
    if (menu?.isConnected) return menu;
    menu = document.createElement('div');
    menu.className = className;
    menu.hidden = true;
    menu.setAttribute('role', 'menu');
    menu.setAttribute('aria-label', ariaLabel);
    document.body.append(menu);
    document.addEventListener('click', (event) => {
      if (!menu || menu.hidden) return;
      const target = event.target instanceof Node ? event.target : null;
      if (!target) return;
      if (button.contains(target) || menu.contains(target)) return;
      close();
    }, true);
    document.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') close();
    });
    window.addEventListener('resize', close);
    return menu;
  }

  function close() {
    if (menu) {
      menu.hidden = true;
      menu.replaceChildren();
    }
    button.setAttribute('aria-expanded', 'false');
  }

  function position() {
    if (!menu) return;
    const rect = button.getBoundingClientRect();
    const width = menu.offsetWidth || 190;
    menu.style.left = `${Math.max(8, Math.min(rect.left, window.innerWidth - width - 8))}px`;
    const height = menu.offsetHeight || 220;
    if (rect.top - height - 8 >= 8) {
      menu.style.top = 'auto';
      menu.style.bottom = `${window.innerHeight - rect.top + 6}px`;
    } else {
      menu.style.bottom = 'auto';
      menu.style.top = `${rect.bottom + 6}px`;
    }
  }

  function open() {
    const node = ensureMenu();
    node.replaceChildren();
    build(node);
    if (node.childElementCount === 0) {
      const empty = document.createElement('div');
      empty.className = 'agent-model-empty';
      empty.textContent = emptyText;
      node.append(empty);
    }
    node.hidden = false;
    button.setAttribute('aria-expanded', 'true');
    position();
  }

  function toggle() {
    if (menu && !menu.hidden) close();
    else open();
  }

  return { close, open, toggle };
}

function createOptionRow(className, label, selected) {
  const row = document.createElement('button');
  row.type = 'button';
  row.className = `${className}${selected ? ' selected' : ''}`;
  row.setAttribute('role', 'menuitemradio');
  row.setAttribute('aria-checked', String(selected));
  const text = document.createElement('span');
  text.textContent = label;
  row.append(text);
  if (selected) row.append(iconSvg('check', 14));
  return row;
}

export function createModelSelector({ view, ui, showError, onCatalogLoaded }) {
  function findCatalogModel(providerId, modelId) {
    const provider = (view.modelCatalog?.providers ?? []).find((item) => item.id === providerId);
    return provider?.models?.find((item) => item.id === modelId) ?? null;
  }

  async function loadModelCatalog() {
    if (view.modelCatalogLoading) return;
    view.modelCatalogLoading = true;
    try {
      const raw = await ui.invoke(
        'provider_catalog',
        {},
        { timeoutMs: 30000 },
      );
      view.modelCatalog = JSON.parse(raw);
      onCatalogLoaded();
    } catch (error) {
      view.modelCatalog = view.modelCatalog ?? { providers: [] };
      showError(`读取模型列表失败：${error.message ?? error}`);
    } finally {
      view.modelCatalogLoading = false;
    }
  }

  function renderSessionModelSelectors(ui, readonly) {
    const selection = view.modelSelection ?? {};
    const providers = view.modelCatalog?.providers ?? [];
    const currentProvider = selection.provider ?? view.modelCatalog?.default_provider ?? '';
    const currentModel = selection.model ?? view.model ?? '';
    if (ui.modelSelect) {
      ui.modelSelect.disabled = readonly || view.running;
      const provider = providers.find((item) => item.id === currentProvider);
      const providerName = provider?.name || provider?.id || currentProvider;
      const model = findCatalogModel(currentProvider, currentModel);
      let label = model?.name || model?.id || currentModel || '选择模型';
      if (providers.length > 1 && providerName) label += ` · ${providerName}`;
      const modelLabel = ui.modelSelect.querySelector('.agent-model-label');
      if (modelLabel) modelLabel.textContent = label;
      ui.modelSelect.title = `本会话模型：${label}`;
      ui.modelSelect.setAttribute('aria-label', `本会话模型：${label}`);
    }
    if (ui.effortSelect) {
      ui.effortSelect.disabled = readonly || view.running;
      const model = findCatalogModel(currentProvider, currentModel) ?? findCatalogModel('', currentModel);
      const levels = Array.isArray(model?.effort_levels) ? model.effort_levels : [];
      const currentEffort = selection.reasoning_effort ?? '';
      const validEffort = levels.includes(currentEffort) ? currentEffort : '';
      const defaultLabel = model?.default_effort ? `默认 (${model.default_effort})` : '默认';
      const label = validEffort || defaultLabel;
      const effortLabel = ui.effortSelect.querySelector('.agent-effort-label');
      if (effortLabel) effortLabel.textContent = label;
      ui.effortSelect.title = `本会话推理等级：${label}`;
      ui.effortSelect.setAttribute('aria-label', `本会话推理等级：${label}`);
      ui.effortSelect.hidden = levels.length === 0 && !currentEffort;
    }
  }

  function createComposerControls(updateSessionOptions) {
    const modelSelect = document.createElement('button');
    modelSelect.type = 'button';
    modelSelect.className = 'agent-model-select';
    modelSelect.setAttribute('aria-haspopup', 'menu');
    modelSelect.setAttribute('aria-expanded', 'false');
    const modelLabel = document.createElement('span');
    modelLabel.className = 'agent-model-label';
    modelSelect.append(modelLabel, iconSvg('chevronDown', 12));

    const effortSelect = document.createElement('button');
    effortSelect.type = 'button';
    effortSelect.className = 'agent-effort-select';
    effortSelect.setAttribute('aria-haspopup', 'menu');
    effortSelect.setAttribute('aria-expanded', 'false');
    const effortLabel = document.createElement('span');
    effortLabel.className = 'agent-effort-label';
    effortSelect.append(effortLabel, iconSvg('chevronDown', 12));

    let modelMenu = null;
    let effortMenu = null;

    function buildModelMenu(menu) {
      const selection = view.modelSelection ?? {};
      const providers = view.modelCatalog?.providers ?? [];
      const currentProvider = selection.provider ?? view.modelCatalog?.default_provider ?? '';
      const currentModel = selection.model ?? view.model ?? '';
      let selected = false;
      for (const provider of providers) {
        const providerName = provider.name || provider.id;
        const group = document.createElement('div');
        group.className = 'agent-model-group';
        group.setAttribute('role', 'group');
        group.setAttribute('aria-label', providerName);
        group.textContent = providerName;
        menu.append(group);
        const models = Array.isArray(provider.models) && provider.models.length > 0
          ? provider.models
          : [{ id: provider.default_model, name: provider.default_model, effort_levels: [] }];
        for (const model of models) {
          const isSelected = provider.id === currentProvider && model.id === currentModel;
          if (isSelected) selected = true;
          const label = `${model.name || model.id}${providers.length > 1 ? ` · ${providerName}` : ''}`;
          const row = createOptionRow('agent-model-option', label, isSelected);
          row.addEventListener('click', async () => {
            modelMenu.close();
            const option = findCatalogModel(provider.id, model.id);
            let effort = view.modelSelection?.reasoning_effort ?? null;
            if (effort && !(option?.effort_levels ?? []).includes(effort)) effort = null;
            await updateSessionOptions({ provider: provider.id, model: model.id, reasoning_effort: effort });
          });
          menu.append(row);
        }
      }
      if (!selected && currentModel) {
        const label = currentProvider ? `${currentModel} · ${currentProvider}` : currentModel;
        const row = createOptionRow('agent-model-option', label, true);
        row.addEventListener('click', async () => {
          modelMenu.close();
          const option = findCatalogModel(currentProvider, currentModel);
          let effort = view.modelSelection?.reasoning_effort ?? null;
          if (effort && !(option?.effort_levels ?? []).includes(effort)) effort = null;
          await updateSessionOptions({ provider: currentProvider || 'default', model: currentModel, reasoning_effort: effort });
        });
        menu.append(row);
      }
    }

    function buildEffortMenu(menu) {
      const selection = view.modelSelection ?? {};
      const currentProvider = selection.provider ?? view.modelCatalog?.default_provider ?? '';
      const currentModel = selection.model ?? view.model ?? '';
      const model = findCatalogModel(currentProvider, currentModel) ?? findCatalogModel('', currentModel);
      const levels = Array.isArray(model?.effort_levels) ? model.effort_levels : [];
      const currentEffort = selection.reasoning_effort ?? '';
      const validEffort = levels.includes(currentEffort) ? currentEffort : '';
      const defaultLabel = model?.default_effort ? `默认 (${model.default_effort})` : '默认';
      const defaultRow = createOptionRow('agent-effort-option', defaultLabel, !validEffort);
      defaultRow.addEventListener('click', async () => {
        effortMenu.close();
        await updateSessionOptions({
          provider: selection.provider ?? null,
          model: selection.model ?? null,
          reasoning_effort: null,
        });
      });
      menu.append(defaultRow);
      for (const level of levels) {
        const row = createOptionRow('agent-effort-option', level, validEffort === level);
        row.addEventListener('click', async () => {
          effortMenu.close();
          await updateSessionOptions({
            provider: selection.provider ?? null,
            model: selection.model ?? null,
            reasoning_effort: level,
          });
        });
        menu.append(row);
      }
    }

    modelMenu = createMenuController({
      button: modelSelect,
      className: 'agent-model-menu',
      ariaLabel: '本会话模型',
      emptyText: '没有可用的模型',
      build: buildModelMenu,
    });
    effortMenu = createMenuController({
      button: effortSelect,
      className: 'agent-effort-menu',
      ariaLabel: '本会话推理等级',
      emptyText: '没有可用的推理等级',
      build: buildEffortMenu,
    });
    modelSelect.addEventListener('click', () => modelMenu.toggle());
    effortSelect.addEventListener('click', () => effortMenu.toggle());
    return { modelSelect, effortSelect };
  }

  return { findCatalogModel, loadModelCatalog, renderSessionModelSelectors, createComposerControls };
}
