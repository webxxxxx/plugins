const EFFORT_LABELS = {
  off: 'Off',
  minimal: 'Minimal',
  low: 'Low',
  medium: 'Medium',
  high: 'High',
  xhigh: 'XHigh',
  max: 'Max',
};

// 显示标签对齐 DSH；档位 id 与会话/请求参数保持配置里的原始字符串。
export function formatEffortLabel(level) {
  const text = String(level ?? '').trim();
  if (!text) return '';
  const known = EFFORT_LABELS[text.toLowerCase()];
  if (known) return known;
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function createModelSelector({ view, ui, showError, onCatalogLoaded }) {
  function findCatalogModel(providerId, modelId) {
    const provider = (view.modelCatalog?.providers ?? []).find((item) => item.id === providerId);
    return provider?.models?.find((item) => item.id === modelId) ?? null;
  }

  async function loadModelCatalog(refresh = false) {
    if (view.modelCatalogLoading) return;
    view.modelCatalogLoading = true;
    try {
      const raw = await ui.invoke(
        'provider_catalog',
        refresh ? { refresh: true } : {},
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
    if (ui.modelSelect) {
      ui.modelSelect.replaceChildren();
      ui.modelSelect.disabled = readonly || view.running;
      const currentProvider = selection.provider ?? view.modelCatalog?.default_provider ?? '';
      const currentModel = selection.model ?? view.model ?? '';
      let selected = false;
      for (const provider of providers) {
        const providerName = provider.name || provider.id;
        const group = document.createElement('optgroup');
        group.label = providerName;
        const models = Array.isArray(provider.models) && provider.models.length > 0
          ? provider.models
          : [{ id: provider.default_model, name: provider.default_model, effort_levels: [] }];
        for (const model of models) {
          const option = document.createElement('option');
          option.value = `${provider.id}\u001f${model.id}`;
          option.textContent = `${model.name || model.id}${providers.length > 1 ? ` · ${providerName}` : ''}`;
          if (provider.id === currentProvider && model.id === currentModel) {
            option.selected = true;
            selected = true;
          }
          group.append(option);
        }
        ui.modelSelect.append(group);
      }
      if (!selected && currentModel) {
        const option = document.createElement('option');
        option.value = `${currentProvider || 'default'}\u001f${currentModel}`;
        option.textContent = currentProvider ? `${currentModel} · ${currentProvider}` : currentModel;
        option.selected = true;
        ui.modelSelect.append(option);
      }
    }
    if (ui.effortSelect) {
      ui.effortSelect.replaceChildren();
      ui.effortSelect.disabled = readonly || view.running;
      const currentProvider = selection.provider ?? view.modelCatalog?.default_provider ?? '';
      const currentModel = selection.model ?? view.model ?? '';
      const model = findCatalogModel(currentProvider, currentModel) ?? findCatalogModel('', currentModel);
      const levels = Array.isArray(model?.effort_levels) ? model.effort_levels : [];
      const defaultOption = document.createElement('option');
      defaultOption.value = '';
      defaultOption.textContent = model?.default_effort
        ? `默认 (${formatEffortLabel(model.default_effort)})`
        : '默认';
      ui.effortSelect.append(defaultOption);
      for (const level of levels) {
        const option = document.createElement('option');
        option.value = level;
        option.textContent = formatEffortLabel(level);
        ui.effortSelect.append(option);
      }
      const currentEffort = selection.reasoning_effort ?? '';
      ui.effortSelect.value = levels.includes(currentEffort) ? currentEffort : '';
      ui.effortSelect.hidden = levels.length === 0 && !currentEffort;
    }
  }


  function createComposerControls(updateSessionOptions) {
    const modelSelect = document.createElement('select');
    modelSelect.className = 'agent-model-select';
    modelSelect.title = '本会话模型（来自 openai provider 配置）';
    modelSelect.setAttribute('aria-label', '本会话模型');
    modelSelect.addEventListener('change', async () => {
      const value = modelSelect.value;
      if (!value) return;
      const separator = value.indexOf('\u001f');
      if (separator < 0) return;
      const provider = value.slice(0, separator);
      const model = value.slice(separator + 1);
      const option = findCatalogModel(provider, model);
      let effort = view.modelSelection?.reasoning_effort ?? null;
      if (effort && !(option?.effort_levels ?? []).includes(effort)) effort = null;
      await updateSessionOptions({ provider, model, reasoning_effort: effort });
    });
    const effortSelect = document.createElement('select');
    effortSelect.className = 'agent-effort-select';
    effortSelect.title = '本会话推理等级';
    effortSelect.setAttribute('aria-label', '本会话推理等级');
    effortSelect.addEventListener('change', async () => {
      const selection = view.modelSelection ?? {};
      await updateSessionOptions({
        provider: selection.provider ?? null,
        model: selection.model ?? null,
        reasoning_effort: effortSelect.value || null,
      });
    });
    return { modelSelect, effortSelect };
  }

  return { findCatalogModel, loadModelCatalog, renderSessionModelSelectors, createComposerControls };
}
